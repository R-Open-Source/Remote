using System.Reflection;
using Microsoft.Web.WebView2.Core;

namespace Remote;

internal static class LocalPage
{
    private const string Prefix = "https://remote.invalid/";
    public const string Index = Prefix + "index.html";
    private const string Headers =
        "Cache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer\r\n" +
        "Content-Security-Policy: default-src 'none'; script-src 'self'; style-src 'self'; " +
        "img-src 'self' data:; frame-ancestors 'none'; base-uri 'none'; form-action 'none'";

    public static async Task Configure(CoreWebView2 web, bool smoke)
    {
        var settings = web.Settings;
        settings.AreDevToolsEnabled = false;
        settings.AreBrowserAcceleratorKeysEnabled = false;
        settings.AreDefaultContextMenusEnabled = false;
        settings.AreDefaultScriptDialogsEnabled = false;
        settings.AreHostObjectsAllowed = false;
        settings.IsGeneralAutofillEnabled = false;
        settings.IsPasswordAutosaveEnabled = false;
        settings.IsStatusBarEnabled = false;
        settings.IsZoomControlEnabled = false;
        settings.IsWebMessageEnabled = true;
        settings.IsBuiltInErrorPageEnabled = false;

        bool initialLoad = true;
        web.NavigationStarting += (_, e) =>
        {
            if (initialLoad && e.Uri == Index)
                initialLoad = false;
            else
                e.Cancel = true;
        };
        web.FrameNavigationStarting += (_, e) => e.Cancel = true;
        web.NewWindowRequested += (_, e) => e.Handled = true;
        web.LaunchingExternalUriScheme += (_, e) => e.Cancel = true;
        web.DownloadStarting += (_, e) => e.Cancel = true;
        web.PermissionRequested += (_, e) => e.State = CoreWebView2PermissionState.Deny;

        // This origin has no network backend. Even unknown same-origin paths are denied.
        web.AddWebResourceRequestedFilter("*", CoreWebView2WebResourceContext.All,
            CoreWebView2WebResourceRequestSourceKinds.All);
        web.WebResourceRequested += (_, e) =>
        {
            var request = e.Request;
            var type = request.Uri switch
            {
                Index => "text/html; charset=utf-8",
                Prefix + "styles.css" => "text/css; charset=utf-8",
                Prefix + "app.js" => "text/javascript; charset=utf-8",
                Prefix + "icon.png" => "image/png",
                _ => null
            };
            var content = request.Method == "GET" && type != null
                ? Assembly.GetExecutingAssembly().GetManifestResourceStream(request.Uri[Prefix.Length..])
                : null;
            e.Response = content == null
                ? web.Environment.CreateWebResourceResponse(Stream.Null, 403, "Forbidden", Headers)
                : web.Environment.CreateWebResourceResponse(content, 200, "OK", $"Content-Type: {type}\r\n{Headers}");
        };

        // Only the trusted document receives events. No application data is compiled as JS.
        var acknowledge = smoke
            ? """
              if (e.data.type === 'state' && e.data.phase === 'offline' && e.data.platform === 'Windows') {
                const input = document.getElementById('issuer');
                if (input.value || input.placeholder || !document.getElementById('searchLan').offsetWidth) return;
                document.querySelector('.brand img').decode().then(() =>
                  window.chrome.webview.postMessage('smoke:ready'));
              }
              """
            : "";
        await web.AddScriptToExecuteOnDocumentCreatedAsync($$"""
            if (location.href === '{{Index}}' && window === top) {
              window.chrome.webview.addEventListener('message', e => {
                window.remoteEvent(e.data);
                if (e.data.type === 'frame')
                  requestAnimationFrame(() => window.chrome.webview.postMessage('frame:ready'));
                {{acknowledge}}
              });
            }
            """);
    }
}
