package dev.ran.remote

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.nio.ByteBuffer

class BoundariesTest {
    @Test fun browserOnlyForOriginalIssuer() {
        val issuer = "https://account.example:8400"
        assertTrue(Boundaries.isAuthorization(issuer, "$issuer/oauth/authorize?state=abc"))
        assertTrue(Boundaries.isAuthorization("http://localhost:8780", "http://localhost:8780/oauth/authorize"))
        for (bad in listOf("https://account.example/oauth/authorize", "$issuer/other",
            "$issuer@evil.test/oauth/authorize", "file:///oauth/authorize", "$issuer/oauth/authorize#x")) {
            assertFalse(Boundaries.isAuthorization(issuer, bad))
        }
        assertFalse(Boundaries.isAuthorization("http://account.example", "http://account.example/oauth/authorize"))
    }

    @Test fun webContentCannotInjectPlatformEvents() {
        for (denied in listOf("captureError", "openUrl", "capture", "stopCapture", "remote_import_login")) {
            assertFalse(Boundaries.allowCommand(denied))
        }
        assertTrue(Boundaries.allowCommand("input"))
        assertTrue(Boundaries.allowCommand("stop"))
        assertEquals("app.js", Boundaries.asset(Boundaries.home + "app.js"))
        assertEquals("icon.png", Boundaries.asset(Boundaries.home + "icon.png"))
        assertNull(Boundaries.asset(Boundaries.home + "icon.svg"))
        for (url in listOf("app.js", "file:///app.js", "https://other.example/app.js",
            Boundaries.home + "../app.js", Boundaries.home + "link")) {
            assertNull(Boundaries.asset(url))
        }
    }

    @Test fun preserveAspectAndLimitSize() {
        assertEquals(648 to 1440, Boundaries.imageSize(1080, 2400))
        assertEquals(1440 to 648, Boundaries.imageSize(2400, 1080))
        assertEquals(800 to 600, Boundaries.imageSize(800, 600))
        assertTrue(runCatching { Boundaries.imageSize(0, 10) }.isFailure)
    }

    @Test fun cropPaddingWithNoTrailingBytes() {
        val pixels = ByteBuffer.wrap(byteArrayOf(9, 1, 2, 7, 7, 3, 4))
        pixels.position(1)
        val packed = ByteBuffer.allocate(4)
        Boundaries.copyRows(pixels, packed, 4, 2, 2)
        assertEquals(listOf(1, 2, 3, 4), packed.array().map { it.toInt() })
        assertEquals(1, pixels.position())
        assertTrue(runCatching { Boundaries.copyRows(pixels, packed, 4, 2, 3) }.isFailure)
    }
}
