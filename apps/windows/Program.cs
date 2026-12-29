using System.Diagnostics;
using System.Text.Json;
using Microsoft.Web.WebView2.Core;
using Microsoft.Web.WebView2.WinForms;
using Microsoft.Win32;

namespace Remote;

internal static class Program
{
    [STAThread]
    private static int Main(string[] args)
    {
        var smoke = args is ["--smoke-test"];
        if (!Environment.Is64BitProcess || !Core.CheckPolicy()) return 1;
        ApplicationConfiguration.Initialize();
        using var window = new RemoteWindow(smoke);
        Application.Run(window);
        return window.Success ? 0 : 1;
    }
}

internal sealed class RemoteWindow : Form
{
    private readonly bool smoke;
    private readonly WebView2 view = new() { Dock = DockStyle.Fill };
    private readonly Icon? logo = System.Drawing.Icon.ExtractAssociatedIcon(Application.ExecutablePath);
    private readonly NotifyIcon sharing = new();
    private readonly ContextMenuStrip controls = new();
    private readonly System.Windows.Forms.Timer pump = new() { Interval = 20 };
    private readonly System.Windows.Forms.Timer startup = new() { Interval = 30_000 };
    private bool running, ready, viewer, closing, failed, outstanding;
    private string issuer = "";
    private string? nextFrame;
    public bool Success { get; private set; }

    public RemoteWindow(bool smoke)
    {
        this.smoke = smoke;
        Text = "Remote";
        if (logo != null) Icon = logo;
        StartPosition = FormStartPosition.CenterScreen;
        ClientSize = new Size(1080, 720);
        MinimumSize = new Size(460, 540);
        AutoScaleMode = AutoScaleMode.Dpi;
        if (smoke) { Opacity = 0; ShowInTaskbar = false; }
        Controls.Add(view);

        controls.Items.Add("停止共享", null, (_, _) => Stop());
        sharing.Icon = Icon;
        sharing.ContextMenuStrip = controls;
        sharing.DoubleClick += (_, _) => { Show(); WindowState = FormWindowState.Normal; Activate(); };
        Deactivate += (_, _) => { if (running && viewer) Core.Command(Core.Release); };
        SystemEvents.SessionSwitch += OnSessionSwitch;

        startup.Tick += (_, _) => Fail("启动超时，请检查 WebView2 运行时。");
        pump.Tick += (_, _) =>
        {
            try { Pump(); }
            catch { Fail("界面连接已中断，会话已停止。"); }
        };
    }

    protected override async void OnShown(EventArgs e)
    {
        base.OnShown(e);
        startup.Start();
        try
        {
            var profile = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),
                "Ran", "Remote", "WebView2");
            var env = await CoreWebView2Environment.CreateAsync(userDataFolder: profile);
            if (closing) return;
            await view.EnsureCoreWebView2Async(env);
            if (closing) return;
            view.AllowExternalDrop = false;
            var web = view.CoreWebView2;
            await LocalPage.Configure(web, smoke);
            if (closing) return;
            web.ProcessFailed += (_, _) => Fail("界面进程已停止，请重新打开 Remote。");
            web.WebMessageReceived += Receive;
            Core.Start("Windows");
            running = true;
            web.Navigate(LocalPage.Index);
        }
        catch (WebView2RuntimeNotFoundException)
        {
            Fail("请安装 Microsoft Edge WebView2 运行时后再打开 Remote。");
        }
        catch { Fail("Remote 启动失败，请确认已完整解压 Windows x64 程序包，且 WebView2 已更新。"); }
    }

    private void Receive(object? sender, CoreWebView2WebMessageReceivedEventArgs e)
    {
        if (!running || closing || e.Source != LocalPage.Index) return;
        try
        {
            var json = e.TryGetWebMessageAsString();
            if (smoke && json == "smoke:ready")
            {
                Success = true;
                BeginInvoke(new Action(Close));
                return;
            }
            if (json == "frame:ready") { outstanding = false; return; }
            if (System.Text.Encoding.UTF8.GetByteCount(json) > 32 * 1024) return;
            using var doc = JsonDocument.Parse(json);
            var command = doc.RootElement;
            var type = command.Field("type");
            if (!Core.IsUiCommand(type) || (smoke && type != "ready")) return;
            if (type == "ready")
            {
                if (ready) return;
                ready = true;
                pump.Start();
            }
            if (!ready) return;
            if (type == "login") issuer = command.Field("issuer").Trim().TrimEnd('/');
            if (type is "stop" or "logout") issuer = "";
            Core.Command(json);
        }
        catch (JsonException) { }
        catch (ArgumentException) { }
        catch { Fail("本地界面通信失败，会话已停止。"); }
    }

    private void Pump()
    {
        if (!ready || !running || closing || failed) return;
        var web = view.CoreWebView2;
        for (var i = 0; i < 12 && Core.Next() is { } json; i++)
        {
            using var doc = JsonDocument.Parse(json);
            var item = doc.RootElement;
            switch (item.Field("type"))
            {
                case "openUrl":
                    OpenAuthorization(item.Field("url"));
                    break;
                case "state":
                    var live = item.Field("phase") == "live";
                    viewer = live && item.Field("role") == "viewer";
                    if (!viewer) nextFrame = null;
                    IndicateSharing(live && item.Field("role") == "host",
                        item.TryGetProperty("control", out var control) && control.ValueKind == JsonValueKind.True);
                    if (!smoke) { startup.Stop(); Success = true; }
                    web.PostWebMessageAsJson(json);
                    break;
                case "notice":
                    web.PostWebMessageAsJson(json);
                    break;
                case "frame" when viewer:
                    nextFrame = json;
                    break;
            }
        }
        // A minimized renderer may stop repainting. Keep only the latest unshown frame.
        if (nextFrame != null && !outstanding)
        {
            web.PostWebMessageAsJson(nextFrame);
            outstanding = true;
            nextFrame = null;
        }
    }

    private void OpenAuthorization(string raw)
    {
        var origin = issuer;
        issuer = "";
        if (!smoke && Core.IsAuthorization(origin, raw))
        {
            try
            {
                Process.Start(new ProcessStartInfo(raw) { UseShellExecute = true });
                return;
            }
            catch (System.ComponentModel.Win32Exception) { }
        }
        Stop();
        view.CoreWebView2.PostWebMessageAsJson("""{"type":"notice","message":"无法打开 Reign 授权页，请检查服务地址和默认浏览器。"}""");
    }

    private void IndicateSharing(bool live, bool control)
    {
        if (live == sharing.Visible) return;
        sharing.Text = control ? "Remote 正在共享屏幕并允许控制" : "Remote 正在共享屏幕 · 仅查看";
        Text = live ? sharing.Text : "Remote";
        sharing.Visible = live;
        if (live)
            sharing.ShowBalloonTip(4000, sharing.Text, "右键单击通知区域的 Remote 图标可随时停止共享。", ToolTipIcon.Info);
    }

    private void OnSessionSwitch(object sender, SessionSwitchEventArgs args)
    {
        if (args.Reason is SessionSwitchReason.SessionLock or SessionSwitchReason.SessionLogoff
            or SessionSwitchReason.RemoteDisconnect or SessionSwitchReason.ConsoleDisconnect)
            Stop();
    }

    private void Stop()
    {
        issuer = "";
        if (running) Core.Command(Core.Stop);
    }

    private void Fail(string message)
    {
        if (closing || failed) return;
        failed = true;
        Success = false;
        Stop();
        BeginInvoke(new Action(() =>
        {
            if (!smoke) MessageBox.Show(this, message, "Remote", MessageBoxButtons.OK, MessageBoxIcon.Error);
            Close();
        }));
    }

    protected override void OnFormClosing(FormClosingEventArgs e)
    {
        closing = true;
        startup.Stop();
        pump.Stop();
        Stop();
        // Give the native worker a chance to release held keys before process teardown.
        if (running && (sharing.Visible || viewer))
        {
            var clock = Stopwatch.StartNew();
            while (clock.ElapsedMilliseconds < 1000)
            {
                if (Core.Next() is not { } json) { Thread.Sleep(10); continue; }
                try
                {
                    using var doc = JsonDocument.Parse(json);
                    if (doc.RootElement.Field("phase") is "idle" or "offline") break;
                }
                catch (JsonException) { break; }
            }
        }
        running = false;
        base.OnFormClosing(e);
    }

    protected override void Dispose(bool disposing)
    {
        if (disposing && !IsDisposed)
        {
            SystemEvents.SessionSwitch -= OnSessionSwitch;
            startup.Dispose();
            pump.Dispose();
            sharing.Dispose();
            controls.Dispose();
            logo?.Dispose();
        }
        base.Dispose(disposing);
    }
}
