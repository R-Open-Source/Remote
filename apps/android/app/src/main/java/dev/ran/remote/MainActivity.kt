package dev.ran.remote

import android.Manifest
import android.app.Activity
import android.app.AlertDialog
import android.content.Intent
import android.content.pm.PackageManager
import android.media.projection.MediaProjectionConfig
import android.media.projection.MediaProjectionManager
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.provider.Settings
import android.view.View
import android.view.WindowInsets
import android.view.WindowInsetsController
import android.view.WindowManager
import android.webkit.WebSettings
import android.webkit.WebView
import android.widget.FrameLayout
import org.json.JSONObject

class MainActivity : Activity() {
    private lateinit var web: WebView
    private val main = Handler(Looper.getMainLooper())
    private var ready = false
    private var resumed = false
    private var hostPermission: Boolean? = null
    private var confirmation: AlertDialog? = null
    private var projectionRequest: Int? = null
    private var nextRequest = 100
    private var waitingSettings = false
    private val shareRequested get() = hostPermission != null
    private var live = false
    private var offline = false
    private var scanning = false

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        Engine.start(this)
        web = WebView(this).apply {
            // Android Emulator's SwiftShader repeats SVG tiles over the setup form.
            // Physical devices and the live viewer keep hardware compositing.
            if (Build.HARDWARE == "ranchu") setLayerType(View.LAYER_TYPE_SOFTWARE, null)
            // Assets are served only by LocalUi. The native core owns the network.
            importantForAutofill = View.IMPORTANT_FOR_AUTOFILL_NO_EXCLUDE_DESCENDANTS
            settings.javaScriptEnabled = true
            settings.allowFileAccess = false
            settings.allowContentAccess = false
            settings.mixedContentMode = WebSettings.MIXED_CONTENT_NEVER_ALLOW
            settings.cacheMode = WebSettings.LOAD_NO_CACHE
            webViewClient = LocalUi(assets) { stopAll(); finish() }
            addJavascriptInterface(Commands { command -> main.post { submit(command) } }, "RemoteNative")
        }
        val root = FrameLayout(this)
        root.addView(web)
        @Suppress("DEPRECATION")
        if (Build.VERSION.SDK_INT < 35) window.setDecorFitsSystemWindows(false)
        root.setOnApplyWindowInsetsListener { view, insets ->
            val gaps = insets.getInsets(WindowInsets.Type.systemBars() or
                WindowInsets.Type.displayCutout() or WindowInsets.Type.ime())
            view.setPadding(gaps.left, gaps.top, gaps.right, gaps.bottom)
            insets
        }
        setContentView(root)
        val lightBars = WindowInsetsController.APPEARANCE_LIGHT_STATUS_BARS or
            WindowInsetsController.APPEARANCE_LIGHT_NAVIGATION_BARS
        window.insetsController?.setSystemBarsAppearance(lightBars, lightBars)
        web.loadUrl(Boundaries.home + "index.html")
    }

    private fun submit(command: JSONObject) {
        if (isDestroyed || isFinishing) return
        when (command.getString("type")) {
            "ready" -> if (!ready) {
                ready = true
                main.post(pump)
            }
            "discoverLan" -> if (!offline || !resumed || scanning || shareRequested) return
            "scan" -> {
                if (offline && resumed && !scanning && !shareRequested) {
                    scanning = true
                    @Suppress("DEPRECATION")
                    startActivityForResult(Intent(this, ScanActivity::class.java), 43)
                }
                return
            }
            "stop", "logout" -> endCapture()
        }
        Engine.send(command)
    }

    private val pump = object : Runnable {
        override fun run() {
            if (!ready || isDestroyed || isFinishing) return
            for (i in 0 until 12) {
                val raw = Engine.read() ?: break
                val data = JSONObject(raw)
                when (data.getString("type")) {
                    "capture" -> requestCapture(data.optBoolean("control"))
                    "stopCapture" -> endCapture()
                    "input" -> data.optJSONObject("event")?.let {
                        // While Remote itself is in front, keep its local consent/stop controls private.
                        if (live && (!resumed || it.optString("kind") in setOf("system", "release"))) {
                            RemoteInput.handle(it)
                        }
                    }
                    else -> {
                        if (data.getString("type") == "state") {
                            val phase = data.optString("phase")
                            offline = phase == "offline"
                            live = phase == "live"
                            if (Build.HARDWARE == "ranchu") {
                                val viewer = live && data.optString("role") == "viewer"
                                web.setLayerType(if (viewer) View.LAYER_TYPE_NONE else View.LAYER_TYPE_SOFTWARE, null)
                            }
                            if (!live && shareRequested) {
                                // A P2P → relay handoff keeps the original grant but drops gestures.
                                if (phase == "connecting") RemoteInput.handle(JSONObject().put("kind", "release"))
                                else endCapture()
                            }
                            if (live) window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
                            else window.clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
                        }
                        // 'raw' is emitted exclusively by serde_json in the native core.
                        web.evaluateJavascript("window.remoteEvent($raw)", null)
                    }
                }
            }
            main.postDelayed(this, if (resumed || shareRequested) 24L else 80L)
        }
    }

    private fun requestCapture(control: Boolean) {
        if (!resumed || shareRequested) return failCapture("请在前台确认共享。")
        hostPermission = control
        if (!control) return requestNotification()
        val available = RemoteInput.available()
        confirmation = AlertDialog.Builder(this)
            .setTitle(if (available) "允许对方操作这台设备？" else "需要手动启用远程操作")
            .setMessage(
                "对方将看到整个屏幕，可点击、滑动、切换应用和编辑焦点文本框。" +
                    "共享期间请勿输入敏感信息。可以在通知栏或 Remote 内随时停止共享。" +
                    if (available) "" else "\n\n请在系统辅助功能中启用「Remote 远程操作」，然后返回。仅观看无需开启。"
            )
            .setNegativeButton("取消共享") { _, _ -> failCapture("已取消远程操作。") }
            .setPositiveButton(if (available) "继续" else "打开辅助功能设置") { _, _ ->
                if (available) requestNotification()
                else {
                    waitingSettings = true
                    if (runCatching { startActivity(Intent(Settings.ACTION_ACCESSIBILITY_SETTINGS)) }.isFailure) {
                        failCapture("未能打开辅助功能设置。")
                    }
                }
            }
            .setOnCancelListener { failCapture("已取消远程操作。") }
            .show()
    }

    private fun requestNotification() {
        if (Build.VERSION.SDK_INT >= 33 && checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS)
            != PackageManager.PERMISSION_GRANTED) {
            requestPermissions(arrayOf(Manifest.permission.POST_NOTIFICATIONS), 42)
        } else requestProjection()
    }

    override fun onRequestPermissionsResult(requestCode: Int, permissions: Array<out String>, results: IntArray) {
        super.onRequestPermissionsResult(requestCode, permissions, results)
        if (requestCode == 42 && shareRequested) requestProjection()
    }

    @Suppress("DEPRECATION")
    private fun requestProjection() {
        val control = hostPermission ?: return
        val manager = getSystemService(MediaProjectionManager::class.java)
        try {
            val intent = if (control && Build.VERSION.SDK_INT >= 34) {
                manager.createScreenCaptureIntent(MediaProjectionConfig.createConfigForDefaultDisplay())
            } else manager.createScreenCaptureIntent()
            val id = nextRequest++
            projectionRequest = id
            startActivityForResult(intent, id)
        } catch (_: RuntimeException) {
            failCapture("当前设备无法发起屏幕共享。")
        }
    }

    @Deprecated("Platform callback")
    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        super.onActivityResult(requestCode, resultCode, data)
        if (requestCode == 43) {
            val value = data?.getStringExtra("link")
            if (scanning && offline && resultCode == RESULT_OK && value != null) {
                Engine.send(JSONObject().put("type", "link").put("value", value))
            }
            scanning = false
            return
        }
        if (projectionRequest != requestCode) return
        projectionRequest = null
        val control = hostPermission ?: return
        if (resultCode == RESULT_OK && data != null) {
            try {
                ProjectionService.start(this, data, control)
            } catch (_: RuntimeException) {
                failCapture("无法启动屏幕共享服务，请保持 Remote 在前台。")
            }
        } else failCapture("系统录屏授权已取消。")
    }

    override fun onResume() {
        super.onResume()
        resumed = true
        if (waitingSettings) {
            waitingSettings = false
            if (RemoteInput.available()) requestNotification()
            else failCapture("未启用辅助功能。可重新连接并选择仅观看。")
        }
    }

    override fun onPause() {
        resumed = false
        super.onPause()
    }

    private fun failCapture(message: String) {
        endCapture()
        Engine.captureFailed(message)
    }

    private fun endCapture() {
        live = false
        confirmation?.dismiss()
        confirmation = null
        hostPermission = null
        waitingSettings = false
        projectionRequest = null
        ProjectionService.cancel()
    }

    private fun stopAll() {
        ready = false
        main.removeCallbacksAndMessages(null)
        endCapture()
        Engine.send("stop")
    }

    override fun onDestroy() {
        stopAll()
        web.removeJavascriptInterface("RemoteNative")
        (web.parent as? FrameLayout)?.removeView(web)
        web.destroy()
        super.onDestroy()
    }
}
