package dev.ran.remote

import android.app.Activity
import android.app.KeyguardManager
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.pm.ServiceInfo
import android.content.res.Configuration
import android.graphics.PixelFormat
import android.hardware.display.DisplayManager
import android.hardware.display.VirtualDisplay
import android.media.ImageReader
import android.media.projection.MediaProjection
import android.media.projection.MediaProjectionManager
import android.os.Build
import android.os.Handler
import android.os.HandlerThread
import android.os.Looper
import android.os.PowerManager
import android.view.Display
import android.view.WindowManager

/** One local MediaProjection grant per approved session. Never restart or persist it. */
class ProjectionService : Service() {
    companion object {
        private const val CHANNEL = "remote.screen"
        private const val STOP = "dev.ran.remote.STOP"
        private var current: ProjectionService? = null
        private var generation = 0L

        fun start(context: Context, grant: Intent, control: Boolean) {
            cancel()
            context.startForegroundService(Intent(context, ProjectionService::class.java)
                .putExtra("generation", generation).putExtra("grant", grant).putExtra("control", control))
        }

        fun cancel() {
            generation++
            current?.end()
        }
    }

    private val main = Handler(Looper.getMainLooper())
    private var projection: MediaProjection? = null
    private var display: VirtualDisplay? = null
    private var worker: HandlerThread? = null
    private var control = false
    private var session = -1L
    private var listening = false
    @Volatile private var fullDisplay = Build.VERSION.SDK_INT < 34
    @Volatile private var inputActive = false
    @Volatile private var images: ImageReader? = null

    private val screenOff = object : BroadcastReceiver() {
        override fun onReceive(context: Context, intent: Intent) { end("屏幕已锁定或关闭，共享已停止。") }
    }

    private val callbacks = object : MediaProjection.Callback() {
        override fun onStop() = end("系统已停止屏幕共享。")
        override fun onCapturedContentResize(width: Int, height: Int) {
            if (current !== this@ProjectionService) return
            if (control && sourceSize() != (width to height)) {
                end("仅共享整屏时可以远程操作，请重新连接。")
            } else {
                fullDisplay = true
                resize(width, height)
            }
        }
    }

    private fun sourceSize(): Pair<Int, Int> {
        val screen = getSystemService(DisplayManager::class.java).getDisplay(Display.DEFAULT_DISPLAY)
        val ctx = createDisplayContext(screen).createWindowContext(WindowManager.LayoutParams.TYPE_APPLICATION, null)
        val bounds = ctx.getSystemService(WindowManager::class.java).maximumWindowMetrics.bounds
        return bounds.width() to bounds.height()
    }

    override fun onBind(intent: Intent?) = null

    @Suppress("DEPRECATION")
    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        val id = intent?.getLongExtra("generation", -1L)
        if (intent?.action == STOP) {
            if (id == session) end("已从通知栏停止共享。")
            if (current == null) stopSelf(startId)
            return START_NOT_STICKY
        }
        if (id != generation || current != null) {
            if (current == null) stopSelf(startId)
            return START_NOT_STICKY
        }
        current = this
        session = generation
        fullDisplay = Build.VERSION.SDK_INT < 34
        try {
            control = intent.getBooleanExtra("control", false)
            startForeground(31, notification(), ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PROJECTION)
            check(getSystemService(PowerManager::class.java).isInteractive &&
                !getSystemService(KeyguardManager::class.java).isKeyguardLocked)
            registerReceiver(screenOff, IntentFilter(Intent.ACTION_SCREEN_OFF))
            listening = true
            val grant = requireNotNull(intent.getParcelableExtra<Intent>("grant"))
            val manager = getSystemService(MediaProjectionManager::class.java)
            val active = requireNotNull(manager.getMediaProjection(Activity.RESULT_OK, grant))
            projection = active
            active.registerCallback(callbacks, main)
            worker = HandlerThread("Screen encoder").apply { start() }
            val (w, h) = sourceSize()
            resize(w, h)
            if (control) main.postDelayed({
                if (current === this && !inputActive) end("未获得全屏共享授权，请重新连接。")
            }, 10_000)
        } catch (_: Exception) {
            end("无法启动本次屏幕共享，请检查系统权限。")
        }
        return START_NOT_STICKY
    }

    override fun onConfigurationChanged(newConfig: Configuration) {
        super.onConfigurationChanged(newConfig)
        if (Build.VERSION.SDK_INT < 34 && current === this) {
            val (w, h) = sourceSize()
            resize(w, h)
        }
    }

    // Android 14+ grants cannot create a second display. Replace its surface on rotation.
    private fun resize(width: Int, height: Int) {
        try {
            val (w, h) = Boundaries.imageSize(width, height)
            val old = images
            if (old?.width == w && old.height == h) return
            val thread = worker ?: return
            val handler = Handler(thread.looper)
            val fresh = ImageReader.newInstance(w, h, PixelFormat.RGBA_8888, 3)
            images = fresh
            if (old != null) handler.post { old.close() }
            val encoder = Encoder()
            fresh.setOnImageAvailableListener({ reader ->
                if (images !== reader) return@setOnImageAvailableListener
                try {
                    reader.acquireLatestImage()?.use { image ->
                        if (control && !fullDisplay) return@use
                        val jpeg = encoder.compress(image) ?: return@use
                        if (images === reader) {
                            Engine.frame(jpeg)
                            if (control && !inputActive) main.post { enableInput(reader) }
                        }
                    }
                } catch (_: RuntimeException) {
                    main.post { if (images === reader) end("屏幕采集出错，共享已停止。") }
                }
            }, handler)
            val dpi = resources.displayMetrics.densityDpi
            val active = display
            if (active == null) {
                display = checkNotNull(projection!!.createVirtualDisplay(
                    "Remote", w, h, dpi, DisplayManager.VIRTUAL_DISPLAY_FLAG_AUTO_MIRROR,
                    fresh.surface, null, null
                ))
            } else {
                active.resize(w, h, dpi)
                active.surface = fresh.surface
            }
        } catch (_: Exception) {
            end("系统无法分配共享画面。")
        }
    }

    private fun enableInput(reader: ImageReader) {
        if (inputActive || images !== reader || !control) return
        inputActive = RemoteInput.enable { end("辅助功能已关闭，共享已停止。") }
        if (!inputActive) end("辅助功能不可用。可重新连接并选择仅观看。")
    }

    private fun notification(): Notification {
        getSystemService(NotificationManager::class.java)
            .createNotificationChannel(NotificationChannel(CHANNEL, "共享屏幕", NotificationManager.IMPORTANCE_LOW))
        val flags = PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT
        val stop = PendingIntent.getService(this, session.toInt(),
            Intent(this, ProjectionService::class.java).setAction(STOP).putExtra("generation", session), flags)
        val open = PendingIntent.getActivity(this, 0, Intent(this, MainActivity::class.java), flags)
        return Notification.Builder(this, CHANNEL)
            .setContentTitle(if (control) "对方可以操作这台设备" else "正在共享屏幕")
            .setContentText("打开 Remote 查看连接或停止共享")
            .setSmallIcon(R.drawable.ic_remote)
            .setOngoing(true)
            .setContentIntent(open)
            .addAction(Notification.Action.Builder(null, "停止共享", stop).build())
            .apply {
                if (Build.VERSION.SDK_INT >= 31) {
                    setForegroundServiceBehavior(Notification.FOREGROUND_SERVICE_IMMEDIATE)
                }
            }
            .build()
    }

    private fun end(reason: String? = null) {
        if (current !== this) return
        current = null
        main.removeCallbacksAndMessages(null)
        RemoteInput.disable()
        inputActive = false
        val old = images
        images = null
        display?.release()
        display = null
        worker?.let {
            Handler(it.looper).post { old?.close() }
            it.quitSafely()
        }
        worker = null
        projection?.unregisterCallback(callbacks)
        projection?.stop()
        projection = null
        if (listening) unregisterReceiver(screenOff)
        listening = false
        stopForeground(STOP_FOREGROUND_REMOVE)
        stopSelf()
        if (reason != null) Engine.captureFailed(reason)
    }

    override fun onDestroy() {
        end("屏幕共享服务已退出。")
        super.onDestroy()
    }
}
