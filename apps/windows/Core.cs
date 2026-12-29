using System.Runtime.InteropServices;
using System.Text.Json;

[assembly: DefaultDllImportSearchPaths(DllImportSearchPath.ApplicationDirectory | DllImportSearchPath.System32)]

namespace Remote;

internal static class Core
{
    private const string Library = "remote_core.dll";
    public const string Stop = """{"type":"stop"}""";
    public const string Release = """{"type":"input","event":{"kind":"release"}}""";

    [DllImport(Library, EntryPoint = "remote_start", CallingConvention = CallingConvention.Cdecl)]
    public static extern void Start([MarshalAs(UnmanagedType.LPUTF8Str)] string platform);

    [DllImport(Library, EntryPoint = "remote_command", CallingConvention = CallingConvention.Cdecl)]
    public static extern void Command([MarshalAs(UnmanagedType.LPUTF8Str)] string json);

    [DllImport(Library, EntryPoint = "remote_poll", CallingConvention = CallingConvention.Cdecl)]
    private static extern IntPtr Poll();

    [DllImport(Library, EntryPoint = "remote_free", CallingConvention = CallingConvention.Cdecl)]
    private static extern void Free(IntPtr value);

    public static string? Next()
    {
        var value = Poll();
        if (value == IntPtr.Zero) return null;
        try { return Marshal.PtrToStringUTF8(value); }
        finally { Free(value); }
    }

    public static string Field(this JsonElement e, string key) =>
        e.ValueKind == JsonValueKind.Object && e.TryGetProperty(key, out var v) &&
        v.ValueKind == JsonValueKind.String ? v.GetString()! : "";

    public static bool IsUiCommand(string type) => type is
        "ready" or "login" or "logout" or "host" or "join" or "approve" or "stop" or "input" or "rift";

    // Only a one-shot URL received from the Rust OAuth client is eligible.
    public static bool IsAuthorization(string issuer, string raw) =>
        Uri.TryCreate(raw, UriKind.Absolute, out var url) &&
        Uri.TryCreate(issuer, UriKind.Absolute, out var origin) &&
        url.IsWellFormedOriginalString() && origin.IsWellFormedOriginalString() &&
        (url.Scheme == "https" || (url.Scheme == "http" && url.Host is "localhost" or "127.0.0.1" or "[::1]")) &&
        url.GetLeftPart(UriPartial.Authority) == origin.GetLeftPart(UriPartial.Authority) &&
        url.UserInfo == "" && origin.UserInfo == "" && url.Fragment == "" &&
        url.AbsolutePath == "/oauth/authorize" && url.Query.Length > 1 &&
        origin.PathAndQuery == "/" && origin.Fragment == "";

    public static bool CheckPolicy()
    {
        const string local = "http://localhost:8780";
        const string path = "/oauth/authorize?client_id=remote-desktop";
        return IsUiCommand("ready") && !IsUiCommand("openUrl") && !IsUiCommand("captureError") &&
               IsAuthorization(local, local + path) &&
               IsAuthorization("https://example.org", "https://example.org" + path) &&
               !IsAuthorization(local, "http://localhost:8781" + path) &&
               !IsAuthorization(local, local + "/other") &&
               !IsAuthorization(local, "file:///C:/example.exe") &&
               !IsAuthorization("http://example.org", "http://example.org" + path);
    }
}
