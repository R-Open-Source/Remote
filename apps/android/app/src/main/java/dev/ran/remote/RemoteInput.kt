package dev.ran.remote

import android.accessibilityservice.AccessibilityService
import android.accessibilityservice.GestureDescription
import android.app.KeyguardManager
import android.content.Intent
import android.graphics.Path
import android.graphics.Rect
import android.os.Build
import android.os.Bundle
import android.os.Looper
import android.os.PowerManager
import android.os.SystemClock
import android.text.InputType
import android.view.WindowManager
import android.view.accessibility.AccessibilityEvent
import android.view.accessibility.AccessibilityNodeInfo as Node
import org.json.JSONObject

/** The OS binding alone confers no session permission. All transitions run on the main thread. */
class RemoteInput : AccessibilityService() {
    companion object {
        private var bound: RemoteInput? = null

        fun available(): Boolean = bound != null

        fun enable(onLost: () -> Unit): Boolean {
            check(Looper.myLooper() == Looper.getMainLooper())
            val service = bound ?: return false
            if (service.permission != null || !service.unlocked()) return false
            service.permission = onLost
            return true
        }

        fun disable() {
            check(Looper.myLooper() == Looper.getMainLooper())
            bound?.revoke(notify = false)
        }

        fun handle(event: JSONObject) {
            check(Looper.myLooper() == Looper.getMainLooper())
            val service = bound ?: return
            if (service.permission == null) return
            try {
                if (service.unlocked()) service.applyEvent(event) else service.revoke()
            } catch (_: RuntimeException) {
                // A system interface disappeared during dispatch. Never retry input.
                service.revoke()
            }
        }
    }

    private var permission: (() -> Unit)? = null
    private class Stroke(val screen: Rect, val button: Int) {
        val started = SystemClock.uptimeMillis()
        val path = Path()
        var moves = 0
    }
    private var stroke: Stroke? = null
    private val modifiers = mutableSetOf<String>()

    private fun unlocked() = getSystemService(PowerManager::class.java).isInteractive &&
        !getSystemService(KeyguardManager::class.java).isKeyguardLocked

    private fun release() {
        stroke = null
        modifiers.clear()
    }

    private fun revoke(notify: Boolean = true) {
        val previous = permission
        permission = null
        release()
        if (notify) previous?.invoke()
    }

    override fun onServiceConnected() {
        bound?.revoke()
        bound = this
    }

    private fun detach() {
        if (bound === this) bound = null
        revoke()
    }

    override fun onUnbind(intent: Intent): Boolean {
        detach()
        return super.onUnbind(intent)
    }

    override fun onDestroy() {
        detach()
        super.onDestroy()
    }

    override fun onInterrupt() = revoke()
    override fun onAccessibilityEvent(event: AccessibilityEvent?) = Unit

    private fun applyEvent(e: JSONObject) {
        when (e.opt("kind")) {
            "release" -> release()
            "pointer" -> pointer(e)
            "scroll" -> scroll(e)
            "system" -> {
                release()
                performGlobalAction(when (e.opt("action")) {
                    "back" -> GLOBAL_ACTION_BACK
                    "home" -> GLOBAL_ACTION_HOME
                    "recents" -> GLOBAL_ACTION_RECENTS
                    else -> return
                })
            }
            "text" -> {
                val text = e.opt("text") as? String ?: return
                if (text.length in 1..4096 && '\u0000' !in text) edit("Text", text)
            }
            "key" -> key(e.opt("code") as? String ?: return, e.opt("down") as? Boolean ?: return)
        }
    }

    private fun screen() = getSystemService(WindowManager::class.java).maximumWindowMetrics.bounds

    private fun gesture(path: Path, duration: Long) {
        val stroke = GestureDescription.StrokeDescription(path, 0, duration)
        val gesture = GestureDescription.Builder().addStroke(stroke).build()
        dispatchGesture(gesture, null, null)
    }

    // Commit only complete single-finger gestures. A disconnect discards an unfinished drag.
    private fun pointer(e: JSONObject) {
        val x = e.optDouble("x")
        val y = e.optDouble("y")
        val button = e.optInt("button", 0)
        if (x !in 0.0..1.0 || y !in 0.0..1.0 || (button != 0 && button != 2)) {
            stroke = null
            return
        }
        val action = e.opt("action")
        if (action == "down") stroke = Stroke(screen(), button)
        val pending = stroke ?: return
        val px = ((pending.screen.width() - 1) * x).toFloat()
        val py = ((pending.screen.height() - 1) * y).toFloat()
        when (action) {
            "down" -> pending.path.moveTo(px, py)
            "move" -> if (pending.moves++ < 256) pending.path.lineTo(px, py)
            "up" -> {
                stroke = null
                val elapsed = SystemClock.uptimeMillis() - pending.started
                if (elapsed > 10_000 || pending.screen != screen() || pending.button != button) return
                pending.path.lineTo(px, py)
                gesture(pending.path, if (button == 2) 700L else elapsed.coerceIn(50L, 1_200L))
            }
            else -> stroke = null
        }
    }

    private fun scroll(e: JSONObject) {
        if (stroke != null) return
        val dx = e.optDouble("dx", 0.0)
        val dy = e.optDouble("dy", 0.0)
        if (!dx.isFinite() || !dy.isFinite() || (dx == 0.0 && dy == 0.0)) return
        val rect = screen()
        val x = rect.exactCenterX()
        val y = rect.exactCenterY()
        val distanceX = dx.toFloat().coerceIn(-120f, 120f) * x / 300f
        val distanceY = dy.toFloat().coerceIn(-120f, 120f) * y / 300f
        gesture(Path().apply {
            moveTo(x + distanceX, y + distanceY)
            lineTo(x - distanceX, y - distanceY)
        }, 200L)
    }

    private fun key(code: String, down: Boolean) {
        when (code) {
            "ShiftLeft", "ShiftRight", "AltLeft", "AltRight", "MetaLeft", "MetaRight",
            "ControlLeft", "ControlRight" -> {
                if (down) modifiers.add(code) else modifiers.remove(code)
                return
            }
        }
        if (!down || modifiers.any { !it.startsWith("Shift") }) return
        val shifted = modifiers.isNotEmpty()
        when {
            code == "Escape" -> performGlobalAction(GLOBAL_ACTION_BACK)
            code == "Space" -> edit("Text", " ")
            code.length == 4 && code.startsWith("Key") && code.last() in 'A'..'Z' ->
                edit("Text", if (shifted) code.takeLast(1) else code.takeLast(1).lowercase())
            code.length == 6 && code.startsWith("Digit") && code.last() in '0'..'9' ->
                edit("Text", if (shifted) ")!@#\$%^&*("[code.last() - '0'].toString() else code.takeLast(1))
            code in setOf("Backspace", "Delete", "Enter", "ArrowLeft", "ArrowRight", "Home", "End") ->
                edit(code)
        }
    }

    private fun Node.sensitive(): Boolean {
        if (isPassword || (Build.VERSION.SDK_INT >= 34 && isAccessibilityDataSensitive)) return true
        val variation = inputType and InputType.TYPE_MASK_VARIATION
        return when (inputType and InputType.TYPE_MASK_CLASS) {
            InputType.TYPE_CLASS_NUMBER -> variation == InputType.TYPE_NUMBER_VARIATION_PASSWORD
            InputType.TYPE_CLASS_TEXT -> variation == InputType.TYPE_TEXT_VARIATION_PASSWORD ||
                variation == InputType.TYPE_TEXT_VARIATION_VISIBLE_PASSWORD ||
                variation == InputType.TYPE_TEXT_VARIATION_WEB_PASSWORD
            else -> false
        }
    }

    private fun Node.moveCursor(position: Int) {
        performAction(Node.ACTION_SET_SELECTION, Bundle().apply {
            putInt(Node.ACTION_ARGUMENT_SELECTION_START_INT, position)
            putInt(Node.ACTION_ARGUMENT_SELECTION_END_INT, position)
        })
    }

    @Suppress("DEPRECATION")
    private fun edit(code: String, input: String = "") {
        // Inspect only the focused control. No clipboard or global event subscription.
        val field = findFocus(Node.FOCUS_INPUT) ?: return
        try {
            if (!field.refresh() || !field.isEditable || !field.isEnabled || !field.isFocused ||
                !field.isVisibleToUser || field.sensitive()) return
            if (code == "Enter" && field.performAction(Node.AccessibilityAction.ACTION_IME_ENTER.id)) return
            if (code == "Enter" && !field.isMultiLine) return
            val current = if (field.isShowingHintText) "" else field.text?.toString().orEmpty()
            if (current.length > 32_768) return
            var start = minOf(field.textSelectionStart, field.textSelectionEnd)
            var end = maxOf(field.textSelectionStart, field.textSelectionEnd)
            if (current.isEmpty()) { start = 0; end = 0 }
            if (start < 0 || end > current.length) return
            val left = if (start > 0) Character.offsetByCodePoints(current, start, -1) else 0
            val right = if (end < current.length) Character.offsetByCodePoints(current, end, 1) else end
            when (code) {
                "Home" -> return field.moveCursor(0)
                "End" -> return field.moveCursor(current.length)
                "ArrowLeft" -> return field.moveCursor(if (start == end) left else start)
                "ArrowRight" -> return field.moveCursor(if (start == end) right else end)
                "Backspace" -> if (start == end) start = left
                "Delete" -> if (start == end) end = right
            }
            val replacement = if (code == "Enter") "\n" else input
            if (start == end && replacement.isEmpty()) return
            val value = current.replaceRange(start, end, replacement)
            if (field.maxTextLength >= 0 && value.length > field.maxTextLength) return
            val args = Bundle().apply { putCharSequence(Node.ACTION_ARGUMENT_SET_TEXT_CHARSEQUENCE, value) }
            if (field.performAction(Node.ACTION_SET_TEXT, args)) field.moveCursor(start + replacement.length)
        } finally {
            if (Build.VERSION.SDK_INT < 33) field.recycle()
        }
    }
}
