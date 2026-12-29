package dev.ran.remote

import android.graphics.Bitmap
import android.media.Image
import android.os.SystemClock
import java.io.ByteArrayOutputStream
import java.nio.ByteBuffer

/** The display driver may pad every row. Never encode the padding as screen pixels. */
internal class Encoder {
    private var last = 0L
    private var source: Bitmap? = null
    private var packed: ByteBuffer? = null
    private val bytes = ByteArrayOutputStream(128 * 1024)

    fun compress(image: Image): ByteArray? {
        val now = SystemClock.elapsedRealtime()
        if (now - last < 80) return null
        last = now
        val plane = image.planes[0]
        check(plane.pixelStride == 4)
        val picture = source ?: Bitmap.createBitmap(image.width, image.height, Bitmap.Config.ARGB_8888)
            .also { source = it }
        if (plane.rowStride == picture.rowBytes) {
            picture.copyPixelsFromBuffer(plane.buffer)
        } else {
            val data = packed ?: ByteBuffer.allocateDirect(picture.byteCount).also { packed = it }
            Boundaries.copyRows(plane.buffer, data, plane.rowStride, picture.rowBytes, image.height)
            picture.copyPixelsFromBuffer(data)
        }
        bytes.reset()
        check(picture.compress(Bitmap.CompressFormat.JPEG, 70, bytes))
        return bytes.toByteArray()
    }
}
