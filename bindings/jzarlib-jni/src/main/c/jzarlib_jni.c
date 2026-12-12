#include <jni.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

#include "czarlib.h"

static char *copy_java_bytes(JNIEnv *env, jbyteArray input) {
    if (input == NULL) {
        return NULL;
    }
    jsize length = (*env)->GetArrayLength(env, input);
    char *result = malloc((size_t)length + 1);
    if (result == NULL) {
        return NULL;
    }
    (*env)->GetByteArrayRegion(env, input, 0, length, (jbyte *)result);
    if ((*env)->ExceptionCheck(env)) {
        free(result);
        return NULL;
    }
    if (memchr(result, '\0', (size_t)length) != NULL) {
        free(result);
        return NULL;
    }
    result[length] = '\0';
    return result;
}

static jstring new_java_string(JNIEnv *env, const char *input) {
    if (input == NULL) {
        return NULL;
    }
    const unsigned char *source = (const unsigned char *)input;
    size_t input_length = strlen(input);
    jchar *utf16 = malloc((input_length + 1) * sizeof(jchar));
    if (utf16 == NULL) {
        return NULL;
    }

    size_t out_length = 0;
    for (size_t index = 0; index < input_length;) {
        uint32_t codepoint;
        unsigned char first = source[index++];
        if (first < 0x80) {
            codepoint = first;
        } else if ((first & 0xe0) == 0xc0 && index < input_length) {
            codepoint = ((uint32_t)(first & 0x1f) << 6)
                | (uint32_t)(source[index++] & 0x3f);
            if (codepoint < 0x80) goto invalid_utf8;
        } else if ((first & 0xf0) == 0xe0 && index + 1 < input_length) {
            codepoint = ((uint32_t)(first & 0x0f) << 12)
                | ((uint32_t)(source[index] & 0x3f) << 6)
                | (uint32_t)(source[index + 1] & 0x3f);
            index += 2;
            if (codepoint < 0x800 || (codepoint >= 0xd800 && codepoint <= 0xdfff)) {
                goto invalid_utf8;
            }
        } else if ((first & 0xf8) == 0xf0 && index + 2 < input_length) {
            codepoint = ((uint32_t)(first & 0x07) << 18)
                | ((uint32_t)(source[index] & 0x3f) << 12)
                | ((uint32_t)(source[index + 1] & 0x3f) << 6)
                | (uint32_t)(source[index + 2] & 0x3f);
            index += 3;
            if (codepoint < 0x10000 || codepoint > 0x10ffff) goto invalid_utf8;
        } else {
            goto invalid_utf8;
        }

        if (codepoint <= 0xffff) {
            utf16[out_length++] = (jchar)codepoint;
        } else {
            codepoint -= 0x10000;
            utf16[out_length++] = (jchar)(0xd800 + (codepoint >> 10));
            utf16[out_length++] = (jchar)(0xdc00 + (codepoint & 0x3ff));
        }
    }
    jstring result = (*env)->NewString(env, utf16, (jsize)out_length);
    free(utf16);
    return result;

invalid_utf8:
    free(utf16);
    return NULL;
}

static jobjectArray make_result(
    JNIEnv *env, const char *response, const char *error) {
    jclass string_class = (*env)->FindClass(env, "java/lang/String");
    if (string_class == NULL) {
        return NULL;
    }
    jobjectArray result = (*env)->NewObjectArray(env, 2, string_class, NULL);
    if (result == NULL) {
        return NULL;
    }
    if (response != NULL) {
        jstring value = new_java_string(env, response);
        if (value == NULL) {
            return NULL;
        }
        (*env)->SetObjectArrayElement(env, result, 0, value);
        (*env)->DeleteLocalRef(env, value);
    }
    if (error != NULL) {
        jstring value = new_java_string(env, error);
        if (value == NULL) {
            return NULL;
        }
        (*env)->SetObjectArrayElement(env, result, 1, value);
        (*env)->DeleteLocalRef(env, value);
    }
    return result;
}

JNIEXPORT jobjectArray JNICALL
Java_org_zar_jarlib_jni_ZarLibrary_executeNative(
    JNIEnv *env, jclass class, jbyteArray operation_bytes, jbyteArray request_bytes) {
    (void)class;
    char *operation = copy_java_bytes(env, operation_bytes);
    char *request = copy_java_bytes(env, request_bytes);
    if ((*env)->ExceptionCheck(env)) {
        free(operation);
        free(request);
        return NULL;
    }
    if (operation == NULL || request == NULL) {
        free(operation);
        free(request);
        return make_result(env, NULL, "invalid or unallocatable JNI input");
    }

    char *response = NULL;
    char *error = NULL;
    int status = czarlib_execute_json(operation, request, &response, &error);
    free(operation);
    free(request);

    const char *message = error;
    if (status == 2 && message == NULL) {
        message = "czarlib rejected its arguments or could not allocate output";
    } else if (status == 3 && message == NULL) {
        message = "czarlib caught a Rust panic";
    } else if (status != 0 && message == NULL) {
        message = "czarlib operation failed without an error message";
    }

    jobjectArray result = make_result(
        env, status == 0 ? response : NULL, status == 0 ? NULL : message);
    czarlib_string_free(response);
    czarlib_string_free(error);
    return result;
}

typedef struct {
    JavaVM *vm;
    jobject bridge;
    jmethodID event;
    jmethodID cancelled;
    jmethodID confirm;
} control_bridge;

static JNIEnv *control_env(control_bridge *bridge, int *attached) {
    JNIEnv *env = NULL;
    *attached = 0;
    jint result = (*bridge->vm)->GetEnv(bridge->vm, (void **)&env, JNI_VERSION_1_6);
    if (result == JNI_EDETACHED) {
#ifdef __ANDROID__
        result = (*bridge->vm)->AttachCurrentThread(bridge->vm, &env, NULL);
#else
        result = (*bridge->vm)->AttachCurrentThread(bridge->vm, (void **)&env, NULL);
#endif
        if (result != JNI_OK)
            return NULL;
        *attached = 1;
    } else if (result != JNI_OK) {
        return NULL;
    }
    return env;
}

static int control_call(control_bridge *bridge, jmethodID method, int kind,
        const char *message, uint64_t value) {
    int attached;
    JNIEnv *env = control_env(bridge, &attached);
    if (env == NULL) return -1;
    jint result = -1;
    jstring text = NULL;
    if (message != NULL) {
        text = new_java_string(env, message);
        if (text == NULL) goto done;
    }
    if (method == bridge->event)
        result = (*env)->CallIntMethod(env, bridge->bridge, method, (jint)kind, text, (jlong)value);
    else if (method == bridge->confirm)
        result = (*env)->CallIntMethod(env, bridge->bridge, method, text);
    else
        result = (*env)->CallIntMethod(env, bridge->bridge, method);
done:
    if (text != NULL) (*env)->DeleteLocalRef(env, text);
    if ((*env)->ExceptionCheck(env)) {
        (*env)->ExceptionClear(env);
        result = -1;
    }
    if (attached) (*bridge->vm)->DetachCurrentThread(bridge->vm);
    return (int)result;
}

static int control_event(void *context, uint32_t kind, const char *message, uint64_t value) {
    control_bridge *bridge = context;
    return control_call(bridge, bridge->event, (int)kind, message, value);
}

static int control_cancelled(void *context) {
    control_bridge *bridge = context;
    return control_call(bridge, bridge->cancelled, 0, NULL, 0);
}

static int control_confirm(void *context, const char *prompt) {
    control_bridge *bridge = context;
    return control_call(bridge, bridge->confirm, 0, prompt, 0);
}

JNIEXPORT jobjectArray JNICALL
Java_org_zar_jarlib_jni_ZarLibrary_executeWithCallbacksNative(
    JNIEnv *env, jclass class, jbyteArray operation_bytes, jbyteArray request_bytes,
    jobject callbacks, jboolean progress, jboolean cancellation, jboolean overwrite) {
    (void)class;
    char *operation = copy_java_bytes(env, operation_bytes);
    char *request = copy_java_bytes(env, request_bytes);
    if ((*env)->ExceptionCheck(env)) {
        free(operation);
        free(request);
        return NULL;
    }
    if (operation == NULL || request == NULL) {
        free(operation);
        free(request);
        return make_result(env, NULL, "invalid or unallocatable JNI input");
    }
    control_bridge bridge = {0};
    jclass bridge_class = (*env)->GetObjectClass(env, callbacks);
    if (bridge_class == NULL || (*env)->GetJavaVM(env, &bridge.vm) != JNI_OK) goto setup_failed;
    bridge.event = (*env)->GetMethodID(env, bridge_class, "event", "(ILjava/lang/String;J)I");
    bridge.cancelled = (*env)->GetMethodID(env, bridge_class, "cancelled", "()I");
    bridge.confirm = (*env)->GetMethodID(env, bridge_class, "confirm", "(Ljava/lang/String;)I");
    if (bridge.event == NULL || bridge.cancelled == NULL || bridge.confirm == NULL) goto setup_failed;
    bridge.bridge = (*env)->NewGlobalRef(env, callbacks);
    if (bridge.bridge == NULL) goto setup_failed;
    czarlib_progress_callbacks controls = {
        &bridge, progress ? control_event : NULL,
        cancellation ? control_cancelled : NULL, overwrite ? control_confirm : NULL
    };
    char *response = NULL;
    char *error = NULL;
    int status = czarlib_execute_json_with_callbacks(operation, request, &controls, &response, &error);
    (*env)->DeleteGlobalRef(env, bridge.bridge);
    (*env)->DeleteLocalRef(env, bridge_class);
    free(operation);
    free(request);
    const char *message = error != NULL ? error : "czarlib operation failed without an error message";
    jobjectArray result = make_result(env, status == 0 ? response : NULL, status == 0 ? NULL : message);
    czarlib_string_free(response);
    czarlib_string_free(error);
    return result;
setup_failed:
    if (bridge_class != NULL) (*env)->DeleteLocalRef(env, bridge_class);
    free(operation);
    free(request);
    if ((*env)->ExceptionCheck(env)) return NULL;
    return make_result(env, NULL, "could not initialize JNI callback bridge");
}

typedef struct {
    JNIEnv *env;
    jmethodID read;
    jmethodID write;
    jmethodID seek;
    jmethodID flush;
    jthrowable exception;
} stream_call;

typedef struct {
    stream_call *call;
    jobject bridge;
} stream_context;

static void capture_exception(stream_call *call) {
    JNIEnv *env = call->env;
    if ((*env)->ExceptionCheck(env)) {
        jthrowable exception = (*env)->ExceptionOccurred(env);
        (*env)->ExceptionClear(env);
        if (call->exception == NULL) {
            call->exception = exception;
        } else {
            (*env)->DeleteLocalRef(env, exception);
        }
    }
}

static void throw_named(JNIEnv *env, const char *name, const char *message) {
    jclass type = (*env)->FindClass(env, name);
    if (type != NULL) {
        (*env)->ThrowNew(env, type, message);
        (*env)->DeleteLocalRef(env, type);
    }
}

static int copy_password(JNIEnv *env, jbyteArray input, czarlib_bytes *out) {
    if (input == NULL) return 0;
    jsize length = (*env)->GetArrayLength(env, input);
    unsigned char *data = malloc(length == 0 ? 1 : (size_t)length);
    if (data == NULL) return 0;
    (*env)->GetByteArrayRegion(env, input, 0, length, (jbyte *)data);
    if ((*env)->ExceptionCheck(env)) {
        volatile unsigned char *wipe = data;
        for (jsize i = 0; i < length; i++) wipe[i] = 0;
        free(data);
        return 0;
    }
    out->data = data;
    out->length = (size_t)length;
    return 1;
}

static void free_password(czarlib_bytes *bytes) {
    volatile unsigned char *wipe = (volatile unsigned char *)bytes->data;
    for (size_t i = 0; i < bytes->length; i++) wipe[i] = 0;
    free((void *)bytes->data);
}

static int copy_password_entries(JNIEnv *env, jobjectArray commits, jobjectArray values,
        czarlib_commit_password **out, jsize *count) {
    *count = (*env)->GetArrayLength(env, values);
    if ((*env)->GetArrayLength(env, commits) != *count) return 0;
    if (*count == 0) return 1;
    *out = calloc((size_t)*count, sizeof(**out));
    if (*out == NULL) return 0;
    for (jsize i = 0; i < *count; i++) {
        jbyteArray commit = (*env)->GetObjectArrayElement(env, commits, i);
        if ((*env)->ExceptionCheck(env)) return 0;
        jbyteArray value = (*env)->GetObjectArrayElement(env, values, i);
        if ((*env)->ExceptionCheck(env)) {
            if (commit != NULL) (*env)->DeleteLocalRef(env, commit);
            return 0;
        }
        if (commit != NULL) (*out)[i].commit = copy_java_bytes(env, commit);
        if (!(*env)->ExceptionCheck(env) && value != NULL && (*out)[i].commit != NULL) {
            (void)copy_password(env, value, &(*out)[i].password);
        }
        if (commit != NULL) (*env)->DeleteLocalRef(env, commit);
        if (value != NULL) (*env)->DeleteLocalRef(env, value);
        if ((*out)[i].commit == NULL || (*out)[i].password.data == NULL) return 0;
    }
    return 1;
}

static void free_password_entries(czarlib_commit_password *passwords, jsize count) {
    for (jsize i = 0; passwords != NULL && i < count; i++) {
        free((void *)passwords[i].commit);
        free_password(&passwords[i].password);
    }
    free(passwords);
}

JNIEXPORT jstring JNICALL
Java_org_zar_jarlib_jni_ZarLibrary_removeCommitsNative(
    JNIEnv *env, jclass class, jbyteArray archive_bytes, jobjectArray commits_array,
    jbyteArray output_bytes, jbyteArray default_bytes, jobjectArray password_commits,
    jobjectArray password_values, jintArray validated_array) {
    (void)class;
    char *archive = NULL, *output = NULL, *error = NULL;
    char **commits = NULL;
    czarlib_commit_password *passwords = NULL;
    czarlib_bytes default_password = {0};
    jstring result = NULL;
    jsize count = 0, password_count = 0;
    int status = 2, validated = 0;
    const char *message = "invalid or unallocatable JNI input";
    if (archive_bytes == NULL || commits_array == NULL || password_commits == NULL
            || password_values == NULL || validated_array == NULL
            || (*env)->GetArrayLength(env, validated_array) != 1) goto cleanup;
    count = (*env)->GetArrayLength(env, commits_array);
    archive = copy_java_bytes(env, archive_bytes);
    if (output_bytes != NULL) output = copy_java_bytes(env, output_bytes);
    if (archive == NULL || (output_bytes != NULL && output == NULL)) goto cleanup;
    if (count > 0) {
        commits = calloc((size_t)count, sizeof(*commits));
        if (commits == NULL) goto cleanup;
    }
    for (jsize i = 0; i < count; i++) {
        jbyteArray value = (*env)->GetObjectArrayElement(env, commits_array, i);
        if (value == NULL) goto cleanup;
        commits[i] = copy_java_bytes(env, value);
        (*env)->DeleteLocalRef(env, value);
        if (commits[i] == NULL) goto cleanup;
    }
    if (default_bytes != NULL && !copy_password(env, default_bytes, &default_password)) goto cleanup;
    if (!copy_password_entries(env, password_commits, password_values, &passwords, &password_count))
        goto cleanup;
    status = czarlib_remove_archive_commits(
        archive, (const char *const *)commits, (size_t)count, output,
        default_bytes == NULL ? NULL : &default_password, passwords, (size_t)password_count,
        &validated, &error);
    if (status == 0) {
        jint value = validated;
        (*env)->SetIntArrayRegion(env, validated_array, 0, 1, &value);
        message = NULL;
    } else if (error != NULL) {
        message = error;
    } else {
        message = "czarlib commit removal failed without an error message";
    }
cleanup:
    if (!(*env)->ExceptionCheck(env) && message != NULL) {
        result = new_java_string(env, message);
        if (result == NULL && !(*env)->ExceptionCheck(env))
            throw_named(env, "java/lang/OutOfMemoryError", "could not allocate JNI error");
    }
    czarlib_string_free(error);
    free(archive);
    free(output);
    for (jsize i = 0; commits != NULL && i < count; i++) free(commits[i]);
    free(commits);
    free_password_entries(passwords, password_count);
    free_password(&default_password);
    return result;
}

JNIEXPORT jstring JNICALL
Java_org_zar_jarlib_jni_ZarLibrary_renameEntriesNative(
    JNIEnv *env, jclass class, jbyteArray archive_bytes, jobjectArray from_array,
    jobjectArray to_array, jbyteArray base_bytes, jbyteArray default_bytes,
    jobjectArray password_commits, jobjectArray password_values,
    jbyteArray aead_bytes, jbyteArray scope_bytes) {
    (void)class;
    char *archive = NULL, *base = NULL, *aead = NULL, *scope = NULL, *error = NULL;
    czarlib_archive_rename *renames = NULL;
    czarlib_commit_password *passwords = NULL;
    czarlib_bytes default_password = {0};
    jsize count = 0, password_count = 0;
    jstring result = NULL;
    const char *message = "invalid or unallocatable JNI input";
    if (archive_bytes == NULL || from_array == NULL || to_array == NULL
            || password_commits == NULL || password_values == NULL) goto cleanup;
    count = (*env)->GetArrayLength(env, from_array);
    if ((*env)->GetArrayLength(env, to_array) != count) goto cleanup;
    archive = copy_java_bytes(env, archive_bytes);
    if ((*env)->ExceptionCheck(env)) goto cleanup;
    if (base_bytes != NULL) base = copy_java_bytes(env, base_bytes);
    if ((*env)->ExceptionCheck(env)) goto cleanup;
    if (aead_bytes != NULL) aead = copy_java_bytes(env, aead_bytes);
    if ((*env)->ExceptionCheck(env)) goto cleanup;
    if (scope_bytes != NULL) scope = copy_java_bytes(env, scope_bytes);
    if ((*env)->ExceptionCheck(env)) goto cleanup;
    if (archive == NULL || (base_bytes != NULL && base == NULL)
            || (aead_bytes != NULL && aead == NULL) || (scope_bytes != NULL && scope == NULL))
        goto cleanup;
    if (count > 0) {
        renames = calloc((size_t)count, sizeof(*renames));
        if (renames == NULL) goto cleanup;
    }
    for (jsize i = 0; i < count; i++) {
        jbyteArray from = (*env)->GetObjectArrayElement(env, from_array, i);
        if ((*env)->ExceptionCheck(env)) goto cleanup;
        jbyteArray to = (*env)->GetObjectArrayElement(env, to_array, i);
        if ((*env)->ExceptionCheck(env)) {
            if (from != NULL) (*env)->DeleteLocalRef(env, from);
            goto cleanup;
        }
        if (from != NULL) renames[i].from = copy_java_bytes(env, from);
        if (!(*env)->ExceptionCheck(env) && to != NULL) renames[i].to = copy_java_bytes(env, to);
        if (from != NULL) (*env)->DeleteLocalRef(env, from);
        if (to != NULL) (*env)->DeleteLocalRef(env, to);
        if (renames[i].from == NULL || renames[i].to == NULL) goto cleanup;
    }
    if (default_bytes != NULL && !copy_password(env, default_bytes, &default_password)) goto cleanup;
    if (!copy_password_entries(env, password_commits, password_values, &passwords, &password_count))
        goto cleanup;
    int status = czarlib_rename_archive_entries(archive, renames, (size_t)count, base,
        default_bytes == NULL ? NULL : &default_password, passwords, (size_t)password_count,
        aead, scope, &error);
    if (status == 0) message = NULL;
    else if (error != NULL) message = error;
    else message = "czarlib rename failed without an error message";
cleanup:
    if (!(*env)->ExceptionCheck(env) && message != NULL) {
        result = new_java_string(env, message);
        if (result == NULL && !(*env)->ExceptionCheck(env))
            throw_named(env, "java/lang/OutOfMemoryError", "could not allocate JNI error");
    }
    czarlib_string_free(error);
    free(archive);
    free(base);
    free(aead);
    free(scope);
    for (jsize i = 0; renames != NULL && i < count; i++) {
        free((void *)renames[i].from);
        free((void *)renames[i].to);
    }
    free(renames);
    free_password_entries(passwords, password_count);
    free_password(&default_password);
    return result;
}

static int stream_read(void *opaque, unsigned char *buffer, size_t length, size_t *count) {
    stream_context *context = opaque;
    stream_call *call = context->call;
    JNIEnv *env = call->env;
    *count = 0;
    if (call->exception != NULL) return 1;
    if (length == 0) return 0;
    jsize size = (jsize)(length > 65536 ? 65536 : length);
    jbyteArray bytes = (*env)->NewByteArray(env, size);
    if (bytes == NULL) {
        capture_exception(call);
        return 1;
    }
    jint n = (*env)->CallIntMethod(env, context->bridge, call->read, bytes);
    if (!(*env)->ExceptionCheck(env) && (n < 0 || n > size)) {
        throw_named(env, "java/io/IOException", "invalid stream read count");
    }
    if (!(*env)->ExceptionCheck(env) && n > 0) {
        (*env)->GetByteArrayRegion(env, bytes, 0, n, (jbyte *)buffer);
    }
    capture_exception(call);
    (*env)->DeleteLocalRef(env, bytes);
    if (call->exception != NULL) return 1;
    *count = (size_t)n;
    return 0;
}

static int stream_write(void *opaque, const unsigned char *buffer, size_t length, size_t *count) {
    stream_context *context = opaque;
    stream_call *call = context->call;
    JNIEnv *env = call->env;
    *count = 0;
    if (call->exception != NULL) return 1;
    if (length == 0) return 0;
    jsize size = (jsize)(length > 65536 ? 65536 : length);
    jbyteArray bytes = (*env)->NewByteArray(env, size);
    if (bytes == NULL) {
        capture_exception(call);
        return 1;
    }
    (*env)->SetByteArrayRegion(env, bytes, 0, size, (const jbyte *)buffer);
    jint n = 0;
    if (!(*env)->ExceptionCheck(env)) {
        n = (*env)->CallIntMethod(env, context->bridge, call->write, bytes);
    }
    if (!(*env)->ExceptionCheck(env) && (n <= 0 || n > size)) {
        throw_named(env, "java/io/IOException", "invalid stream write count");
    }
    capture_exception(call);
    (*env)->DeleteLocalRef(env, bytes);
    if (call->exception != NULL) return 1;
    *count = (size_t)n;
    return 0;
}

static int stream_seek(void *opaque, int32_t origin, int64_t offset, uint64_t *position) {
    stream_context *context = opaque;
    stream_call *call = context->call;
    JNIEnv *env = call->env;
    *position = 0;
    if (call->exception != NULL) return 1;
    jlong result = (*env)->CallLongMethod(env, context->bridge, call->seek,
                                           (jint)origin, (jlong)offset);
    if (!(*env)->ExceptionCheck(env) && result < 0) {
        throw_named(env, "java/io/IOException", "invalid stream seek position");
    }
    capture_exception(call);
    if (call->exception != NULL) return 1;
    *position = (uint64_t)result;
    return 0;
}

static int stream_flush(void *opaque) {
    stream_context *context = opaque;
    stream_call *call = context->call;
    JNIEnv *env = call->env;
    if (call->exception != NULL) return 1;
    (*env)->CallVoidMethod(env, context->bridge, call->flush);
    capture_exception(call);
    return call->exception != NULL;
}

static int init_stream_call(stream_call *call, JNIEnv *env, jobject bridge) {
    memset(call, 0, sizeof(*call));
    call->env = env;
    jclass type = (*env)->GetObjectClass(env, bridge);
    if (type == NULL) return 0;
    call->read = (*env)->GetMethodID(env, type, "read", "([B)I");
    if (call->read != NULL) call->write = (*env)->GetMethodID(env, type, "write", "([B)I");
    if (call->write != NULL) call->seek = (*env)->GetMethodID(env, type, "seek", "(IJ)J");
    if (call->seek != NULL) call->flush = (*env)->GetMethodID(env, type, "flush", "()V");
    (*env)->DeleteLocalRef(env, type);
    return call->flush != NULL;
}

static jstring stream_result(JNIEnv *env, stream_call *call, int status, char *error) {
    jstring result = NULL;
    if (call->exception != NULL) {
        (*env)->Throw(env, call->exception);
        (*env)->DeleteLocalRef(env, call->exception);
    } else if (status != 0) {
        const char *message = error != NULL ? error : "czarlib streaming operation failed";
        result = new_java_string(env, message);
        if (result == NULL && !(*env)->ExceptionCheck(env)) {
            throw_named(env, "java/lang/OutOfMemoryError", "could not convert native error");
        }
    }
    czarlib_string_free(error);
    return result;
}

typedef struct {
    stream_call endpoint;
    stream_call transport;
    stream_context connection;
    jobject recovery;
    jmethodID connect;
    jmethodID failed;
    jmethodID release;
} recovery_call;

static int recovery_failure(recovery_call *call) {
    JNIEnv *env = call->endpoint.env;
    jthrowable failure = call->transport.exception;
    call->transport.exception = NULL;
    if (failure == NULL) return CZARLIB_RECOVERY_ERROR;
    jint result = (*env)->CallIntMethod(env, call->recovery, call->failed, failure);
    (*env)->DeleteLocalRef(env, failure);
    if ((*env)->ExceptionCheck(env)) {
        capture_exception(&call->endpoint);
        return CZARLIB_RECOVERY_ERROR;
    }
    return result >= CZARLIB_RECOVERY_ERROR && result <= CZARLIB_RECOVERY_WOULD_BLOCK
        ? result : CZARLIB_RECOVERY_ERROR;
}

static int recovery_read(void *opaque, unsigned char *buffer, size_t length, size_t *count) {
    recovery_call *call = opaque;
    int status = stream_read(&call->connection, buffer, length, count);
    return status ? recovery_failure(call) : CZARLIB_RECOVERY_OK;
}

static int recovery_write(void *opaque, const unsigned char *buffer, size_t length, size_t *count) {
    recovery_call *call = opaque;
    int status = stream_write(&call->connection, buffer, length, count);
    return status ? recovery_failure(call) : CZARLIB_RECOVERY_OK;
}

static int recovery_flush(void *opaque) {
    recovery_call *call = opaque;
    int status = stream_flush(&call->connection);
    return status ? recovery_failure(call) : CZARLIB_RECOVERY_OK;
}

static void recovery_release(void *opaque) {
    recovery_call *call = opaque;
    JNIEnv *env = call->endpoint.env;
    (*env)->CallVoidMethod(env, call->recovery, call->release);
    capture_exception(&call->endpoint);
    (*env)->DeleteLocalRef(env, call->connection.bridge);
    call->connection.bridge = NULL;
}

static int recovery_connect(void *opaque, czarlib_recovery_connection *out) {
    recovery_call *call = opaque;
    JNIEnv *env = call->endpoint.env;
    if (call->endpoint.exception != NULL) return CZARLIB_RECOVERY_ERROR;
    jobject bridge = (*env)->CallObjectMethod(env, call->recovery, call->connect);
    capture_exception(&call->transport);
    if (call->transport.exception != NULL) return recovery_failure(call);
    if (bridge == NULL) {
        throw_named(env, "java/lang/IllegalStateException", "recovery connector returned no stream");
        capture_exception(&call->endpoint);
        return CZARLIB_RECOVERY_ERROR;
    }
    call->connection = (stream_context){&call->transport, bridge};
    out->stream = (czarlib_stream){call, recovery_read, recovery_write, NULL};
    out->flush = recovery_flush;
    out->release = recovery_release;
    return CZARLIB_RECOVERY_OK;
}

JNIEXPORT jstring JNICALL
Java_org_zar_jarlib_jni_ZarLibrary_recoverableNative(
    JNIEnv *env, jclass type, jobject endpoint, jobject recovery,
    jboolean sending, jint max_reconnects, jlong delay_millis) {
    (void)type;
    if (max_reconnects < 0 || delay_millis < 0) {
        throw_named(env, "java/lang/IllegalArgumentException", "recovery options must be nonnegative");
        return NULL;
    }
    recovery_call call = {0};
    if (!init_stream_call(&call.endpoint, env, endpoint) ||
        !init_stream_call(&call.transport, env, endpoint)) return NULL;
    call.recovery = recovery;
    jclass recovery_type = (*env)->GetObjectClass(env, recovery);
    if (recovery_type == NULL) return NULL;
    call.connect = (*env)->GetMethodID(env, recovery_type, "connect",
        "()Lorg/zar/jarlib/jni/ZarLibrary$StreamBridge;");
    if (call.connect != NULL)
        call.failed = (*env)->GetMethodID(env, recovery_type, "failed", "(Ljava/lang/Throwable;)I");
    if (call.failed != NULL)
        call.release = (*env)->GetMethodID(env, recovery_type, "release", "()V");
    (*env)->DeleteLocalRef(env, recovery_type);
    if (call.release == NULL) return NULL;
    stream_context endpoint_context = {&call.endpoint, endpoint};
    czarlib_stream stream = {&endpoint_context, sending ? stream_read : NULL,
                              sending ? NULL : stream_write, NULL};
    char *error = NULL;
    int status = sending
        ? czarlib_send_recoverable_stream(&stream, &call, recovery_connect,
                                           (size_t)max_reconnects, (uint64_t)delay_millis, &error)
        : czarlib_receive_recoverable_stream(&stream, &call, recovery_connect,
                                              (size_t)max_reconnects, (uint64_t)delay_millis, &error);
    return stream_result(env, &call.endpoint, status, error);
}

JNIEXPORT jstring JNICALL
Java_org_zar_jarlib_jni_ZarLibrary_createFromReadersNative(
    JNIEnv *env, jclass type, jobject archive, jobjectArray paths,
    jobjectArray inputs, jbyteArray options_bytes) {
    (void)type;
    stream_call call;
    if (!init_stream_call(&call, env, archive)) return NULL;
    jsize count = (*env)->GetArrayLength(env, paths);
    czarlib_stream_input *native_inputs = calloc((size_t)count + 1, sizeof(*native_inputs));
    stream_context *contexts = calloc((size_t)count + 1, sizeof(*contexts));
    char *options = copy_java_bytes(env, options_bytes);
    if (native_inputs == NULL || contexts == NULL || options == NULL) {
        if (!(*env)->ExceptionCheck(env))
            throw_named(env, "java/lang/OutOfMemoryError", "could not allocate stream inputs");
        goto cleanup;
    }
    for (jsize i = 0; i < count; i++) {
        jbyteArray path = (jbyteArray)(*env)->GetObjectArrayElement(env, paths, i);
        if ((*env)->ExceptionCheck(env)) goto cleanup;
        native_inputs[i].path = copy_java_bytes(env, path);
        (*env)->DeleteLocalRef(env, path);
        if (native_inputs[i].path == NULL) {
            if (!(*env)->ExceptionCheck(env))
                throw_named(env, "java/lang/OutOfMemoryError", "could not allocate stream path");
            goto cleanup;
        }
        jobject bridge = (*env)->GetObjectArrayElement(env, inputs, i);
        if ((*env)->ExceptionCheck(env)) goto cleanup;
        contexts[i].bridge = (*env)->NewGlobalRef(env, bridge);
        (*env)->DeleteLocalRef(env, bridge);
        if (contexts[i].bridge == NULL) goto cleanup;
        contexts[i].call = &call;
        native_inputs[i].stream = (czarlib_stream){&contexts[i], stream_read, NULL, NULL};
    }
    stream_context archive_context = {&call, archive};
    czarlib_stream archive_stream = {&archive_context, stream_read, stream_write, stream_seek};
    char *error = NULL;
    int status = czarlib_create_archive_from_readers(
        &archive_stream, native_inputs, (size_t)count, options, &error);
    jstring result = stream_result(env, &call, status, error);
    for (jsize i = 0; i < count; i++) {
        free((void *)native_inputs[i].path);
        if (contexts[i].bridge != NULL) (*env)->DeleteGlobalRef(env, contexts[i].bridge);
    }
    free(native_inputs);
    free(contexts);
    free(options);
    return result;

cleanup:
    if (native_inputs != NULL) {
        for (jsize i = 0; i < count; i++) free((void *)native_inputs[i].path);
    }
    if (contexts != NULL) {
        for (jsize i = 0; i < count; i++) {
            if (contexts[i].bridge != NULL) (*env)->DeleteGlobalRef(env, contexts[i].bridge);
        }
    }
    free(native_inputs);
    free(contexts);
    free(options);
    return NULL;
}

JNIEXPORT jstring JNICALL
Java_org_zar_jarlib_jni_ZarLibrary_extractToWriterNative(
    JNIEnv *env, jclass type, jobject archive, jbyteArray path_bytes,
    jobject output, jbyteArray options_bytes, jlongArray written_array) {
    (void)type;
    stream_call call;
    if (!init_stream_call(&call, env, archive)) return NULL;
    char *path = copy_java_bytes(env, path_bytes);
    char *options = (*env)->ExceptionCheck(env) ? NULL : copy_java_bytes(env, options_bytes);
    if (path == NULL || options == NULL) {
        free(path);
        free(options);
        if (!(*env)->ExceptionCheck(env))
            throw_named(env, "java/lang/OutOfMemoryError", "could not allocate stream arguments");
        return NULL;
    }
    stream_context archive_context = {&call, archive};
    stream_context output_context = {&call, output};
    czarlib_stream archive_stream = {&archive_context, stream_read, NULL, stream_seek};
    czarlib_stream output_stream = {&output_context, NULL, stream_write, NULL};
    uint64_t written = 0;
    char *error = NULL;
    int status = czarlib_extract_single_file_to_writer(
        &archive_stream, path, &output_stream, options, &written, &error);
    free(path);
    free(options);
    if (status == 0 && call.exception == NULL) {
        if (written > INT64_MAX) {
            throw_named(env, "java/io/IOException", "extracted byte count exceeds Java long");
        } else {
            jlong value = (jlong)written;
            (*env)->SetLongArrayRegion(env, written_array, 0, 1, &value);
        }
    }
    return stream_result(env, &call, status, error);
}

JNIEXPORT jobjectArray JNICALL
Java_org_zar_jarlib_jni_ZarLibrary_inspectReaderNative(
    JNIEnv *env, jclass type, jobject archive, jbyteArray operation_bytes, jbyteArray options_bytes,
    jobject callbacks, jboolean progress, jboolean cancellation) {
    (void)type;
    stream_call call;
    if (!init_stream_call(&call, env, archive)) return NULL;
    char *operation = copy_java_bytes(env, operation_bytes);
    char *options = (*env)->ExceptionCheck(env) ? NULL : copy_java_bytes(env, options_bytes);
    if (operation == NULL || options == NULL) {
        free(operation);
        free(options);
        if (!(*env)->ExceptionCheck(env))
            throw_named(env, "java/lang/OutOfMemoryError", "could not allocate stream arguments");
        return NULL;
    }
    stream_context context = {&call, archive};
    czarlib_stream source = {&context, stream_read, NULL, stream_seek};
    char *response = NULL;
    char *error = NULL;
    int status;
    if (callbacks == NULL) {
        status = czarlib_execute_reader_json(&source, operation, options, &response, &error);
    } else {
        control_bridge bridge = {0};
        jclass bridge_class = (*env)->GetObjectClass(env, callbacks);
        if (bridge_class == NULL || (*env)->GetJavaVM(env, &bridge.vm) != JNI_OK) {
            if (bridge_class != NULL) (*env)->DeleteLocalRef(env, bridge_class);
            free(operation);
            free(options);
            if (!(*env)->ExceptionCheck(env))
                throw_named(env, "java/lang/IllegalStateException", "could not initialize JNI callback bridge");
            return NULL;
        }
        bridge.event = (*env)->GetMethodID(env, bridge_class, "event", "(ILjava/lang/String;J)I");
        bridge.cancelled = (*env)->GetMethodID(env, bridge_class, "cancelled", "()I");
        (*env)->DeleteLocalRef(env, bridge_class);
        if (bridge.event == NULL || bridge.cancelled == NULL) {
            free(operation);
            free(options);
            return NULL;
        }
        bridge.bridge = callbacks;
        czarlib_progress_callbacks controls = {
            &bridge, progress ? control_event : NULL, cancellation ? control_cancelled : NULL, NULL
        };
        status = czarlib_execute_reader_json_with_callbacks(
                &source, operation, options, &controls, &response, &error);
    }
    free(operation);
    free(options);
    jstring error_string = stream_result(env, &call, status, error);
    jobjectArray result = NULL;
    if (!(*env)->ExceptionCheck(env)) {
        jclass string_class = (*env)->FindClass(env, "java/lang/String");
        if (string_class != NULL) {
            result = (*env)->NewObjectArray(env, 2, string_class, NULL);
            if (result != NULL && status == 0 && response != NULL) {
                jstring value = new_java_string(env, response);
                if (value != NULL) {
                    (*env)->SetObjectArrayElement(env, result, 0, value);
                    (*env)->DeleteLocalRef(env, value);
                } else if (!(*env)->ExceptionCheck(env)) {
                    throw_named(env, "java/lang/OutOfMemoryError", "could not convert native response");
                }
            }
            if (result != NULL && error_string != NULL)
                (*env)->SetObjectArrayElement(env, result, 1, error_string);
            (*env)->DeleteLocalRef(env, string_class);
        }
    }
    if (error_string != NULL) (*env)->DeleteLocalRef(env, error_string);
    czarlib_string_free(response);
    return result;
}

typedef struct {
    czarlib_compressed_stream *handle;
    stream_context context;
} compressed_stream;

static void compressed_throw_result(JNIEnv *env, stream_call *call, int status, char *error) {
    jstring message = stream_result(env, call, status, error);
    if (message == NULL) return;
    jclass type = (*env)->FindClass(env, "org/zar/jarlib/jni/ZarException");
    if (type != NULL) {
        jmethodID constructor = (*env)->GetMethodID(env, type, "<init>", "(Ljava/lang/String;)V");
        if (constructor != NULL) {
            jobject exception = (*env)->NewObject(env, type, constructor, message);
            if (exception != NULL) {
                (*env)->Throw(env, (jthrowable)exception);
                (*env)->DeleteLocalRef(env, exception);
            }
        }
        (*env)->DeleteLocalRef(env, type);
    }
    (*env)->DeleteLocalRef(env, message);
}

static int compressed_id(JNIEnv *env, jbyteArray bytes, czarlib_stream_block_id *id) {
    if (bytes == NULL) return 0;
    if ((*env)->GetArrayLength(env, bytes) != 20) {
        throw_named(env, "java/lang/IllegalArgumentException", "invalid compressed stream block ID");
        return -1;
    }
    unsigned char raw[20];
    (*env)->GetByteArrayRegion(env, bytes, 0, 20, (jbyte *)raw);
    if ((*env)->ExceptionCheck(env)) return -1;
    memcpy(id->stream_id, raw, 16);
    id->block_index = ((uint32_t)raw[16] << 24) | ((uint32_t)raw[17] << 16)
        | ((uint32_t)raw[18] << 8) | (uint32_t)raw[19];
    return 1;
}

JNIEXPORT jlong JNICALL
Java_org_zar_jarlib_jni_ZarLibrary_compressedNewNative(
    JNIEnv *env, jclass type, jboolean readable, jboolean writable, jboolean legacy,
    jbyteArray next_write, jbyteArray next_read) {
    (void)type;
    czarlib_stream_block_id write_id, read_id;
    int has_write = compressed_id(env, next_write, &write_id);
    if (has_write < 0) return 0;
    int has_read = compressed_id(env, next_read, &read_id);
    if (has_read < 0) return 0;
    compressed_stream *wrapper = calloc(1, sizeof(*wrapper));
    if (wrapper == NULL) {
        throw_named(env, "java/lang/OutOfMemoryError", "could not allocate compressed stream");
        return 0;
    }
    czarlib_stream transport = {&wrapper->context, readable ? stream_read : NULL,
                                writable ? stream_write : NULL, NULL};
    char *error = NULL;
    int status = czarlib_compressed_stream_new(&transport, writable ? stream_flush : NULL, legacy,
        has_write ? &write_id : NULL, has_read ? &read_id : NULL, &wrapper->handle, &error);
    if (status != 0) {
        stream_call call = {.env = env};
        compressed_throw_result(env, &call, status, error);
        free(wrapper);
        return 0;
    }
    czarlib_string_free(error);
    return (jlong)(uintptr_t)wrapper;
}

static compressed_stream *compressed_context(jlong handle) {
    return (compressed_stream *)(uintptr_t)handle;
}

JNIEXPORT jint JNICALL
Java_org_zar_jarlib_jni_ZarLibrary_compressedReadNative(
    JNIEnv *env, jclass type, jlong handle, jobject bridge, jbyteArray bytes, jint offset, jint length) {
    (void)type;
    compressed_stream *wrapper = compressed_context(handle);
    stream_call call;
    if (!init_stream_call(&call, env, bridge)) return 0;
    unsigned char *buffer = malloc(length ? (size_t)length : 1);
    if (buffer == NULL) {
        throw_named(env, "java/lang/OutOfMemoryError", "could not allocate compressed read buffer");
        return 0;
    }
    wrapper->context = (stream_context){&call, bridge};
    size_t count = 0;
    char *error = NULL;
    int status = czarlib_compressed_stream_read(wrapper->handle, buffer, (size_t)length, &count, &error);
    wrapper->context = (stream_context){0};
    if (status == 0 && call.exception == NULL && count > 0)
        (*env)->SetByteArrayRegion(env, bytes, offset, (jsize)count, (const jbyte *)buffer);
    free(buffer);
    compressed_throw_result(env, &call, status, error);
    return (jint)count;
}

JNIEXPORT jint JNICALL
Java_org_zar_jarlib_jni_ZarLibrary_compressedWriteNative(
    JNIEnv *env, jclass type, jlong handle, jobject bridge, jbyteArray bytes, jint offset, jint length) {
    (void)type;
    compressed_stream *wrapper = compressed_context(handle);
    stream_call call;
    if (!init_stream_call(&call, env, bridge)) return 0;
    unsigned char *buffer = malloc(length ? (size_t)length : 1);
    if (buffer == NULL) {
        throw_named(env, "java/lang/OutOfMemoryError", "could not allocate compressed write buffer");
        return 0;
    }
    (*env)->GetByteArrayRegion(env, bytes, offset, length, (jbyte *)buffer);
    if ((*env)->ExceptionCheck(env)) { free(buffer); return 0; }
    wrapper->context = (stream_context){&call, bridge};
    size_t count = 0;
    char *error = NULL;
    int status = czarlib_compressed_stream_write(wrapper->handle, buffer, (size_t)length, &count, &error);
    wrapper->context = (stream_context){0};
    free(buffer);
    compressed_throw_result(env, &call, status, error);
    return (jint)count;
}

JNIEXPORT void JNICALL
Java_org_zar_jarlib_jni_ZarLibrary_compressedFlushNative(
    JNIEnv *env, jclass type, jlong handle, jobject bridge) {
    (void)type;
    compressed_stream *wrapper = compressed_context(handle);
    stream_call call;
    if (!init_stream_call(&call, env, bridge)) return;
    wrapper->context = (stream_context){&call, bridge};
    char *error = NULL;
    int status = czarlib_compressed_stream_flush(wrapper->handle, &error);
    wrapper->context = (stream_context){0};
    compressed_throw_result(env, &call, status, error);
}

JNIEXPORT jbyteArray JNICALL
Java_org_zar_jarlib_jni_ZarLibrary_compressedBlockIdNative(
    JNIEnv *env, jclass type, jlong handle, jint which) {
    (void)type;
    compressed_stream *wrapper = compressed_context(handle);
    czarlib_stream_block_id id;
    int present = 0;
    char *error = NULL;
    int status = czarlib_compressed_stream_block_id(wrapper->handle, which, &id, &present, &error);
    stream_call call = {.env = env};
    compressed_throw_result(env, &call, status, error);
    if (status != 0 || !present || (*env)->ExceptionCheck(env)) return NULL;
    unsigned char raw[20];
    memcpy(raw, id.stream_id, 16);
    raw[16] = (unsigned char)(id.block_index >> 24);
    raw[17] = (unsigned char)(id.block_index >> 16);
    raw[18] = (unsigned char)(id.block_index >> 8);
    raw[19] = (unsigned char)id.block_index;
    jbyteArray result = (*env)->NewByteArray(env, 20);
    if (result != NULL) (*env)->SetByteArrayRegion(env, result, 0, 20, (const jbyte *)raw);
    return result;
}

JNIEXPORT void JNICALL
Java_org_zar_jarlib_jni_ZarLibrary_compressedFreeNative(JNIEnv *env, jclass type, jlong handle) {
    (void)env;
    (void)type;
    compressed_stream *wrapper = compressed_context(handle);
    if (wrapper != NULL) {
        czarlib_compressed_stream_free(wrapper->handle);
        free(wrapper);
    }
}
