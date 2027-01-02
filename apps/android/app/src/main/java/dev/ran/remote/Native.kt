package dev.ran.remote

import com.sun.jna.Library
import com.sun.jna.Native
import com.sun.jna.Pointer
import org.json.JSONObject

// Only arm64-v8a is packaged. size_t is 64 bits on this ABI.
internal interface RemoteCore : Library {
    fun remote_start_at(platform: String, directory: String)
    fun remote_command(json: String)
    fun remote_poll(): Pointer?
    fun remote_free(value: Pointer)
    fun remote_frame(jpeg: ByteArray, length: Long)
}

internal object Engine {
    private val api by lazy {
        Native.load("remote_core", RemoteCore::class.java, mapOf(Library.OPTION_STRING_ENCODING to "UTF-8"))
    }
    fun start(context: android.content.Context) {
        api.remote_start_at("Android", context.noBackupFilesDir.resolve("reign").absolutePath)
        send(JSONObject().put("type", "machine").put("name", android.os.Build.MODEL))
    }
    fun send(command: JSONObject) = api.remote_command(command.toString())
    fun send(type: String) = send(JSONObject().put("type", type))
    fun captureFailed(message: String) =
        send(JSONObject().put("type", "captureError").put("message", message))

    fun read(): String? {
        val p = api.remote_poll() ?: return null
        return try { p.getString(0, "UTF-8") } finally { api.remote_free(p) }
    }

    fun frame(jpeg: ByteArray) = api.remote_frame(jpeg, jpeg.size.toLong())
}
