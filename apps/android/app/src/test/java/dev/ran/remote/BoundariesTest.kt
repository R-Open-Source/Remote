package dev.ran.remote

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.nio.ByteBuffer

class BoundariesTest {
    @Test fun authOnlyAllowsUiSteps() {
        for (type in listOf("scan", "discoverLan", "cancelLan", "login", "link", "confirmLink", "trust", "authenticate", "deviceKey", "forget", "connectDevice", "refreshDevices", "renameDevice", "logout")) {
            assertTrue(Boundaries.allowCommand(type))
        }
        for (type in listOf("password", "token", "machine", "answer", "host", "join", "acceptCall", "export", "import", "remote_start_at")) {
            assertFalse(Boundaries.allowCommand(type))
        }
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
