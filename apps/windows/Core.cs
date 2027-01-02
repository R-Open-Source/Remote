using System.Runtime.InteropServices;
using System.Text.Json;

[assembly: DefaultDllImportSearchPaths(DllImportSearchPath.ApplicationDirectory | DllImportSearchPath.System32)]

namespace Remote;

internal static class Core
{
    private const string Library = "remote_core.dll";
    public const string Stop = """{"type":"stop"}""";
    public const string Release = """{"type":"input","event":{"kind":"release"}}""";

    [DllImport(Library, EntryPoint = "remote_start_at", CallingConvention = CallingConvention.Cdecl)]
    public static extern void Start([MarshalAs(UnmanagedType.LPUTF8Str)] string platform,
        [MarshalAs(UnmanagedType.LPUTF8Str)] string? directory);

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
        "ready" or "discoverLan" or "cancelLan" or "login" or "link" or "confirmLink" or "trust" or "authenticate" or "deviceKey" or "forget" or
        "connectDevice" or "refreshDevices" or "renameDevice" or "quickLogin" or "quickDecide" or
        "logout" or "approve" or "stop" or "input" or "rift";

    public static bool CheckPolicy() =>
        IsUiCommand("quickLogin") && IsUiCommand("quickDecide") && !IsUiCommand("shutdown") &&
        IsUiCommand("connectDevice") && IsUiCommand("refreshDevices") && IsUiCommand("renameDevice") &&
        !IsUiCommand("host") && !IsUiCommand("join") && !IsUiCommand("machine") && !IsUiCommand("answer") && IsUiCommand("discoverLan") && IsUiCommand("cancelLan") &&
        IsUiCommand("ready") && IsUiCommand("trust") && IsUiCommand("authenticate") &&
        IsUiCommand("link") && IsUiCommand("confirmLink") && !IsUiCommand("scan") &&
        !IsUiCommand("openUrl") && !IsUiCommand("captureError") &&
        !IsUiCommand("remote_import_login") && !IsUiCommand("remote_start_at");
}
