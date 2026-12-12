[CmdletBinding()]
param([string]$RuntimeDirectory)
$ErrorActionPreference = 'Stop'
if (-not $IsWindows -or [Runtime.InteropServices.RuntimeInformation]::OSArchitecture -ne 'X64') {
    throw 'This native loader smoke test requires Windows x64.'
}
$repoRoot = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '../..'))
$runtime = if ($RuntimeDirectory) { [IO.Path]::GetFullPath($RuntimeDirectory) } else { Join-Path $repoRoot 'work/resources/native' }
if (-not $runtime.StartsWith($repoRoot + [IO.Path]::DirectorySeparatorChar, [StringComparison]::OrdinalIgnoreCase)) { throw 'Native smoke directory must be inside the workspace.' }
$manifest = Get-Content -LiteralPath (Join-Path $repoRoot 'native/runtime-windows-x64.json') -Raw | ConvertFrom-Json
& "$env:SystemRoot\System32\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -NonInteractive -ExecutionPolicy Bypass -File (Join-Path $repoRoot 'native/vc-prerequisite.ps1') -CheckOnly
if ($LASTEXITCODE -ne 0) { throw 'Install the separately managed Microsoft VC x64 Runtime prerequisite before native execution. This check does not install it.' }
Add-Type -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.ComponentModel;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;

public static class SurtitleNativeSmoke {
    [DllImport("kernel32", CharSet = CharSet.Unicode, SetLastError = true)]
    static extern IntPtr LoadLibraryExW(string path, IntPtr reserved, uint flags);
    [DllImport("kernel32", CharSet = CharSet.Ansi, SetLastError = true)]
    static extern IntPtr GetProcAddress(IntPtr module, string name);
    [DllImport("kernel32", CharSet = CharSet.Unicode, SetLastError = true)]
    static extern uint GetModuleFileNameW(IntPtr module, StringBuilder path, int capacity);
    [DllImport("kernel32")] static extern bool FreeLibrary(IntPtr module);
    [UnmanagedFunctionPointer(CallingConvention.Cdecl)] delegate uint ApiVersion();
    [UnmanagedFunctionPointer(CallingConvention.Cdecl)] delegate IntPtr PointerCall();
    [UnmanagedFunctionPointer(CallingConvention.Cdecl)] delegate int Initialize(IntPtr context);
    [UnmanagedFunctionPointer(CallingConvention.Cdecl)] delegate void Destroy(IntPtr context);
    [UnmanagedFunctionPointer(CallingConvention.Cdecl)] delegate int Option(IntPtr context, [MarshalAs(UnmanagedType.LPUTF8Str)] string name, [MarshalAs(UnmanagedType.LPUTF8Str)] string value);
    [UnmanagedFunctionPointer(CallingConvention.Cdecl)] delegate IntPtr Property(IntPtr context, [MarshalAs(UnmanagedType.LPUTF8Str)] string name);
    [UnmanagedFunctionPointer(CallingConvention.Cdecl)] delegate void Free(IntPtr memory);
    static T Symbol<T>(IntPtr module, string name) where T : Delegate {
        var ptr = GetProcAddress(module, name);
        if (ptr == IntPtr.Zero) throw new Win32Exception(Marshal.GetLastWin32Error(), "Missing export " + name);
        return Marshal.GetDelegateForFunctionPointer<T>(ptr);
    }
    public static Dictionary<string, object> Run(string directory, string[] expectedFiles) {
        var handles = new Dictionary<string, IntPtr>(StringComparer.OrdinalIgnoreCase);
        var loaded = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
        var order = new List<IntPtr>();
        IntPtr mpv = IntPtr.Zero;
        Destroy destroy = null;
        try {
            // Restrict DLL search to the app-local directory and System32.
            foreach (var file in expectedFiles) {
                var path = Path.GetFullPath(Path.Combine(directory, file));
                if (Path.GetFileName(file) != file) throw new ArgumentException("Native target must be a plain filename");
                var module = LoadLibraryExW(path, IntPtr.Zero, 0x00000100 | 0x00000800);
                if (module == IntPtr.Zero) throw new Win32Exception(Marshal.GetLastWin32Error(), "Cannot load " + path);
                order.Add(module);
                var actual = new StringBuilder(32768);
                if (GetModuleFileNameW(module, actual, actual.Capacity) == 0) throw new Win32Exception(Marshal.GetLastWin32Error());
                if (!String.Equals(Path.GetFullPath(actual.ToString()), path, StringComparison.OrdinalIgnoreCase)) throw new Exception("Loaded non-local module: " + actual);
                handles[file] = module;
                loaded[file] = actual.ToString();
            }
            var mpvLibrary = handles["mpv-2.dll"];
            uint api = Symbol<ApiVersion>(mpvLibrary, "mpv_client_api_version")();
            if ((api >> 16) != 2 || (api & 0xffff) < 7)
                throw new Exception("The public D3D11 render backend requires libmpv client API 2.7 or newer in major version 2");
            if (GetProcAddress(mpvLibrary, "mpv_surtitle_acquire_d3d11_swapchain") != IntPtr.Zero)
                throw new Exception("The bundled libmpv exports the obsolete private Surtitle composition bridge");
            foreach (var name in new[] { "mpv_render_context_create", "mpv_render_context_set_update_callback",
                    "mpv_render_context_update", "mpv_render_context_render", "mpv_render_context_free" })
                if (GetProcAddress(mpvLibrary, name) == IntPtr.Zero) throw new Exception("Missing public render export: " + name);
            mpv = Symbol<PointerCall>(mpvLibrary, "mpv_create")();
            if (mpv == IntPtr.Zero) throw new Exception("mpv_create failed");
            destroy = Symbol<Destroy>(mpvLibrary, "mpv_terminate_destroy");
            var setOption = Symbol<Option>(mpvLibrary, "mpv_set_option_string");
            foreach (var pair in new string[][] { new[] {"config", "no"}, new[] {"ytdl", "no"}, new[] {"terminal", "no"}, new[] {"vo", "libmpv"}, new[] {"ao", "null"} }) {
                int result = setOption(mpv, pair[0], pair[1]);
                if (result < 0 && !(pair[0] == "ytdl" && result == -5)) throw new Exception("mpv option failed: " + pair[0] + " " + result);
            }
            int initialized = Symbol<Initialize>(mpvLibrary, "mpv_initialize")(mpv);
            if (initialized < 0) throw new Exception("mpv_initialize failed: " + initialized);
            var get = Symbol<Property>(mpvLibrary, "mpv_get_property_string");
            var free = Symbol<Free>(mpvLibrary, "mpv_free");
            string ReadProperty(string name) {
                var ptr = get(mpv, name);
                if (ptr == IntPtr.Zero) throw new Exception("Cannot read mpv property " + name);
                try { return Marshal.PtrToStringUTF8(ptr); } finally { free(ptr); }
            }
            var ortBase = Symbol<PointerCall>(handles["onnxruntime.dll"], "OrtGetApiBase")();
            if (ortBase == IntPtr.Zero) throw new Exception("OrtGetApiBase failed");
            var ortVersionCall = Marshal.GetDelegateForFunctionPointer<PointerCall>(Marshal.ReadIntPtr(ortBase, IntPtr.Size));
            var ortVersion = Marshal.PtrToStringUTF8(ortVersionCall());
            return new Dictionary<string, object> {
                {"loadedFiles", loaded}, {"mpvApiVersion", api}, {"mpvVersion", ReadProperty("mpv-version")},
                {"ffmpegVersion", ReadProperty("ffmpeg-version")}, {"onnxruntimeVersion", ortVersion},
                {"mpvInitialized", true}, {"publicD3D11ApiChecked", true},
                {"realVideoSurfaceTested", false}, {"sileroInferenceTested", false}
            };
        } finally {
            if (mpv != IntPtr.Zero && destroy != null) destroy(mpv);
            for (int i = order.Count - 1; i >= 0; i--) FreeLibrary(order[i]);
        }
    }
}
'@
$files = @($manifest.components.runtimeFiles | ForEach-Object { $_.target })
$result = [SurtitleNativeSmoke]::Run($runtime, $files)
$result['testedAt'] = [DateTime]::UtcNow.ToString('o')
$artifactDirectory = Join-Path $repoRoot 'work/artifacts'
New-Item -ItemType Directory -Path $artifactDirectory -Force | Out-Null
$json = $result | ConvertTo-Json -Depth 5
$json | Set-Content -LiteralPath (Join-Path $artifactDirectory 'native-smoke.json') -Encoding utf8
Write-Host $json
