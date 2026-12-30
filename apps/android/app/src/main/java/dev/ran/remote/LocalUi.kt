package dev.ran.remote

import android.content.res.AssetManager
import android.webkit.JavascriptInterface
import android.webkit.WebResourceRequest
import android.webkit.WebResourceResponse
import android.webkit.WebView
import android.webkit.WebViewClient
import java.io.ByteArrayInputStream
import org.json.JSONObject

internal class LocalUi(private val files: AssetManager, private val onGone: () -> Unit) : WebViewClient() {
    private fun forbidden() =
        WebResourceResponse("text/plain", "UTF-8", 403, "Forbidden", emptyMap(), ByteArrayInputStream(byteArrayOf()))

    override fun shouldOverrideUrlLoading(view: WebView, request: WebResourceRequest) = true

    override fun shouldInterceptRequest(view: WebView, request: WebResourceRequest): WebResourceResponse {
        val name = Boundaries.asset(request.url.toString())
        if (name == null || request.method != "GET" || request.isForMainFrame != (name == "index.html")) {
            return forbidden()
        }
        val mime = when (name) {
            "index.html" -> "text/html"
            "app.js" -> "text/javascript"
            "styles.css" -> "text/css"
            "icon.png" -> "image/png"
            else -> return forbidden()
        }
        val headers = mapOf(
            "Cache-Control" to "no-store",
            "Content-Security-Policy" to "default-src 'none'; img-src 'self' data: blob:; script-src 'self'; " +
                "style-src 'self' 'unsafe-inline'; frame-src 'none'; base-uri 'none'; form-action 'none'"
        )
        val charset = if (mime == "image/png") null else "UTF-8"
        return WebResourceResponse(mime, charset, 200, "OK", headers, files.open(name))
    }

    override fun onRenderProcessGone(view: WebView, detail: android.webkit.RenderProcessGoneDetail): Boolean {
        onGone()
        return true
    }
}

internal class Commands(private val receive: (JSONObject) -> Unit) {
    @JavascriptInterface
    fun postMessage(message: String) {
        if (message.length > 65536) return
        val command = runCatching { JSONObject(message) }.getOrNull() ?: return
        if (Boundaries.allowCommand(command.optString("type"))) receive(command)
    }
}
