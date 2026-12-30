package dev.ran.remote

import java.net.URI
import java.nio.ByteBuffer
import kotlin.math.roundToInt

internal object Boundaries {
    const val home = "https://remote.invalid/"
    private val commands = setOf("ready", "login", "logout", "join", "host", "approve", "input", "stop", "rift")

    fun allowCommand(type: String) = type in commands

    fun asset(url: String): String? {
        val name = url.removePrefix(home)
        return name.takeIf { url.startsWith(home) && it in setOf("index.html", "app.js", "styles.css", "icon.png") }
    }

    // Open the system browser only on the issuer selected for this login.
    fun isAuthorization(issuer: String, url: String): Boolean {
        return try {
            val src = URI(issuer.trim().trimEnd('/'))
            val dst = URI(url)
            val secure = src.scheme == "https" || (src.scheme == "http" &&
                src.host in setOf("localhost", "127.0.0.1", "[::1]"))
            secure && src.host != null && src.userInfo == null && src.path.isEmpty() &&
                src.query == null && src.fragment == null && src.scheme == dst.scheme &&
                src.rawAuthority.equals(dst.rawAuthority, true) &&
                dst.rawPath == "/oauth/authorize" && dst.fragment == null
        } catch (_: Exception) {
            false
        }
    }

    fun imageSize(width: Int, height: Int): Pair<Int, Int> {
        require(width > 0 && height > 0)
        val ratio = minOf(1.0, 1440.0 / maxOf(width, height))
        return (width * ratio).roundToInt().coerceAtLeast(1) to
            (height * ratio).roundToInt().coerceAtLeast(1)
    }

    // Android only guarantees that the last row extends through its final pixel.
    fun copyRows(source: ByteBuffer, dest: ByteBuffer, stride: Int, bytes: Int, height: Int) {
        require(bytes in 1..stride && height > 0)
        require((height - 1L) * stride + bytes <= source.remaining())
        val rows = source.duplicate()
        val base = rows.position()
        dest.clear()
        repeat(height) { y ->
            val offset = base + y * stride
            rows.limit(offset + bytes)
            rows.position(offset)
            dest.put(rows)
        }
        dest.flip()
    }
}
