package dev.ran.remote

import android.Manifest
import android.app.Activity
import android.content.Intent
import android.content.pm.PackageManager
import android.graphics.Color
import android.graphics.ImageDecoder
import android.net.Uri
import android.os.Bundle
import android.view.Gravity
import android.view.WindowInsets
import android.widget.Button
import android.widget.LinearLayout
import android.widget.TextView
import com.google.zxing.BarcodeFormat
import com.google.zxing.BinaryBitmap
import com.google.zxing.DecodeHintType
import com.google.zxing.RGBLuminanceSource
import com.google.zxing.common.HybridBinarizer
import com.google.zxing.qrcode.QRCodeReader
import com.journeyapps.barcodescanner.BarcodeView
import com.journeyapps.barcodescanner.CameraPreview
import com.journeyapps.barcodescanner.DefaultDecoderFactory
import kotlin.concurrent.thread

/** Only the local SDK can accept a decoded link. Never open it as an Android URI. */
class ScanActivity : Activity() {
    private lateinit var camera: BarcodeView
    private lateinit var hint: TextView
    private lateinit var pick: Button
    private var active = false
    private var reading = false

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val padding = (18 * resources.displayMetrics.density).toInt()
        val root = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setBackgroundColor(Color.rgb(12, 27, 50))
            setOnApplyWindowInsetsListener { view, insets ->
                val gaps = insets.getInsets(WindowInsets.Type.systemBars() or WindowInsets.Type.displayCutout())
                view.setPadding(gaps.left + padding, gaps.top + padding, gaps.right + padding, gaps.bottom + padding)
                insets
            }
        }
        hint = TextView(this).apply {
            text = "将管理员提供的 Reign 连接码放在画面中央"
            setTextColor(Color.WHITE)
            gravity = Gravity.CENTER
            textSize = 17f
            setPadding(0, 0, 0, padding)
        }
        camera = BarcodeView(this).apply {
            decoderFactory = DefaultDecoderFactory(listOf(BarcodeFormat.QR_CODE))
            setMarginFraction(0.05)
            addStateListener(object : CameraPreview.StateListener {
                override fun previewSized() {}
                override fun previewStarted() {}
                override fun previewStopped() {}
                override fun cameraClosed() {}
                override fun cameraError(error: Exception) { unavailable() }
            })
        }
        pick = Button(this).apply {
            text = "从图片识别"
            setOnClickListener { chooseImage() }
        }
        root.addView(hint)
        root.addView(camera, LinearLayout.LayoutParams(-1, 0, 1f))
        root.addView(pick)
        root.addView(Button(this).apply {
            text = "取消"
            setOnClickListener { finish() }
        })
        setContentView(root)
        if (!packageManager.hasSystemFeature(PackageManager.FEATURE_CAMERA_ANY)) unavailable()
        else if (checkSelfPermission(Manifest.permission.CAMERA) != PackageManager.PERMISSION_GRANTED) {
            if (savedInstanceState == null) requestPermissions(arrayOf(Manifest.permission.CAMERA), 1)
            else unavailable()
        }
    }

    private fun unavailable() {
        hint.text = "相机不可用，可从图片识别或返回粘贴链接。"
    }

    private fun startCamera() {
        if (!active || reading || isFinishing || !packageManager.hasSystemFeature(PackageManager.FEATURE_CAMERA_ANY) ||
            checkSelfPermission(Manifest.permission.CAMERA) != PackageManager.PERMISSION_GRANTED) return
        camera.resume()
        camera.decodeSingle { result -> if (active && !reading) deliver(result.text) }
    }

    override fun onResume() {
        super.onResume()
        active = true
        startCamera()
    }

    override fun onPause() {
        active = false
        camera.pause()
        super.onPause()
    }

    override fun onRequestPermissionsResult(requestCode: Int, permissions: Array<out String>, grantResults: IntArray) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults)
        if (requestCode != 1) return
        if (grantResults.firstOrNull() == PackageManager.PERMISSION_GRANTED) startCamera() else unavailable()
    }

    @Suppress("DEPRECATION")
    private fun chooseImage() {
        if (reading) return
        val intent = Intent(Intent.ACTION_OPEN_DOCUMENT).apply {
            addCategory(Intent.CATEGORY_OPENABLE)
            type = "image/*"
            putExtra(Intent.EXTRA_LOCAL_ONLY, true)
        }
        runCatching { startActivityForResult(intent, 2) }
            .onFailure { hint.text = "无法打开图片，请返回粘贴链接。" }
    }

    @Deprecated("Platform callback")
    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        super.onActivityResult(requestCode, resultCode, data)
        val uri = data?.data ?: return
        if (requestCode != 2 || resultCode != RESULT_OK || uri.scheme != "content") return
        reading = true
        camera.pause()
        pick.isEnabled = false
        thread(name = "remote-qr") {
            val text = runCatching { decode(uri) }.getOrNull()
            runOnUiThread {
                if (isDestroyed || isFinishing) return@runOnUiThread
                reading = false
                pick.isEnabled = true
                if (text != null) deliver(text) else {
                    hint.text = "未识别到二维码，请选择完整、清晰的图片。"
                    startCamera()
                }
            }
        }
    }

    private fun decode(uri: Uri): String {
        val image = ImageDecoder.decodeBitmap(ImageDecoder.createSource(contentResolver, uri)) { decoder, info, _ ->
            val longest = maxOf(info.size.width, info.size.height)
            require(longest in 1..16384)
            decoder.setTargetSampleSize((longest + 2047) / 2048)
            decoder.allocator = ImageDecoder.ALLOCATOR_SOFTWARE
        }
        try {
            val w = image.width
            val h = image.height
            val pixels = IntArray(w * h)
            image.getPixels(pixels, 0, w, 0, 0, w, h)
            val bitmap = BinaryBitmap(HybridBinarizer(RGBLuminanceSource(w, h, pixels)))
            return QRCodeReader().decode(bitmap, mapOf(DecodeHintType.TRY_HARDER to true)).text
        } finally {
            image.recycle()
        }
    }

    private fun deliver(text: String) {
        if (isFinishing || isDestroyed) return
        setResult(RESULT_OK, Intent().putExtra("link", text.takeIf { it.length <= 2300 } ?: ""))
        finish()
    }
}
