# AP 4.K-b, K-V6b: tippt wie ein Mensch in ein echtes Konsolenfenster (Pseudokonsole von Windows).
#
#   konsole.ps1 -Schritte <json> -Ausgabe <txt> [-Frist <s>]
#
# Nur fuer Tests in der Windows-CI (K2-22 in e2e_k2_block.rs). Startet `powershell.exe -NoProfile` und
# arbeitet die Liste ab. Je Eintrag, in dieser Reihenfolge und jedes Feld optional:
#   prozess  warten, bis ein Programm dieses Namens laeuft
#   warte    warten, bis dieser regulaere Ausdruck hinter der letzten Fundstelle steht
#   ruhe     warten, bis so viele Millisekunden nichts Neues erscheint
#   sende    tippen; {HASH16} sind die ersten 16 Zeichen des zuletzt gezeigten Befunds, {FALSCH}
#            dieselben mit anderem letzten Zeichen
#   keine    warten, bis keines dieser Programme mehr laeuft
# Danach `exit`. Der Text des Fensters steht ohne Steuerzeichen in -Ausgabe. Exit 0: alles gesehen.
param(
    [Parameter(Mandatory = $true)][string]$Schritte,
    [Parameter(Mandatory = $true)][string]$Ausgabe,
    [int]$Frist = 120
)
$ErrorActionPreference = 'Stop'

Add-Type -IgnoreWarnings -TypeDefinition @'
using System;
using System.ComponentModel;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;
using Microsoft.Win32.SafeHandles;

public sealed class Konsole
{
    [StructLayout(LayoutKind.Sequential)]
    public struct Coord { public short X; public short Y; }

    [StructLayout(LayoutKind.Sequential)]
    public struct StartupInfo
    {
        public int cb;
        public IntPtr lpReserved, lpDesktop, lpTitle;
        public int dwX, dwY, dwXSize, dwYSize, dwXCountChars, dwYCountChars, dwFillAttribute, dwFlags;
        public short wShowWindow, cbReserved2;
        public IntPtr lpReserved2, hStdInput, hStdOutput, hStdError;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct StartupInfoEx { public StartupInfo StartupInfo; public IntPtr lpAttributeList; }

    [StructLayout(LayoutKind.Sequential)]
    public struct ProcessInformation { public IntPtr hProcess, hThread; public int dwProcessId, dwThreadId; }

    [DllImport("kernel32.dll", SetLastError = true)]
    static extern bool CreatePipe(out SafeFileHandle r, out SafeFileHandle w, IntPtr attr, int size);
    [DllImport("kernel32.dll")]
    static extern int CreatePseudoConsole(Coord size, SafeFileHandle i, SafeFileHandle o, uint flags, out IntPtr pc);
    [DllImport("kernel32.dll")]
    static extern void ClosePseudoConsole(IntPtr pc);
    [DllImport("kernel32.dll", SetLastError = true)]
    static extern bool InitializeProcThreadAttributeList(IntPtr list, int count, int flags, ref IntPtr size);
    [DllImport("kernel32.dll", SetLastError = true)]
    static extern bool UpdateProcThreadAttribute(IntPtr list, uint flags, IntPtr attr, IntPtr value,
        IntPtr size, IntPtr prev, IntPtr ret);
    [DllImport("kernel32.dll", SetLastError = true, CharSet = CharSet.Unicode, EntryPoint = "CreateProcessW")]
    static extern bool CreateProcess(string app, StringBuilder cmd, IntPtr pa, IntPtr ta, bool inherit,
        uint flags, IntPtr env, string dir, ref StartupInfoEx si, out ProcessInformation pi);
    [DllImport("kernel32.dll")]
    static extern uint WaitForSingleObject(IntPtr h, uint ms);
    [DllImport("kernel32.dll")]
    static extern bool TerminateProcess(IntPtr h, uint code);

    readonly object schloss = new object();
    readonly StringBuilder roh = new StringBuilder();
    readonly FileStream ein;
    readonly IntPtr pc;
    readonly ProcessInformation pi;
    readonly Thread leser;

    static void Pruefen(bool gut) { if (!gut) throw new Win32Exception(Marshal.GetLastWin32Error()); }

    public Konsole(string befehl)
    {
        SafeFileHandle einLesen, einSchreiben, ausLesen, ausSchreiben;
        Pruefen(CreatePipe(out einLesen, out einSchreiben, IntPtr.Zero, 0));
        Pruefen(CreatePipe(out ausLesen, out ausSchreiben, IntPtr.Zero, 0));
        Coord groesse;
        groesse.X = 200;
        groesse.Y = 60;
        int hr = CreatePseudoConsole(groesse, einLesen, ausSchreiben, 0, out pc);
        if (hr != 0) Marshal.ThrowExceptionForHR(hr);
        einLesen.Dispose();
        ausSchreiben.Dispose();
        ein = new FileStream(einSchreiben, FileAccess.Write);
        FileStream aus = new FileStream(ausLesen, FileAccess.Read);
        leser = new Thread(delegate() { Lesen(aus); });
        leser.IsBackground = true;
        leser.Start();

        IntPtr bytes = IntPtr.Zero;
        InitializeProcThreadAttributeList(IntPtr.Zero, 1, 0, ref bytes);
        StartupInfoEx si = new StartupInfoEx();
        si.StartupInfo.cb = Marshal.SizeOf(typeof(StartupInfoEx));
        // STARTF_USESTDHANDLES mit leeren Handles: sonst erbte das Fenster die umgeleiteten der CI
        si.StartupInfo.dwFlags = 0x100;
        si.lpAttributeList = Marshal.AllocHGlobal(bytes);
        Pruefen(InitializeProcThreadAttributeList(si.lpAttributeList, 1, 0, ref bytes));
        // PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE
        Pruefen(UpdateProcThreadAttribute(si.lpAttributeList, 0, (IntPtr)0x20016, pc,
            (IntPtr)IntPtr.Size, IntPtr.Zero, IntPtr.Zero));
        // EXTENDED_STARTUPINFO_PRESENT
        Pruefen(CreateProcess(null, new StringBuilder(befehl), IntPtr.Zero, IntPtr.Zero, false, 0x80000,
            IntPtr.Zero, null, ref si, out pi));
    }

    void Lesen(FileStream aus)
    {
        byte[] b = new byte[4096];
        char[] c = new char[8192];
        Decoder d = new UTF8Encoding(false).GetDecoder();
        try
        {
            int n;
            while ((n = aus.Read(b, 0, b.Length)) > 0)
            {
                string t = new string(c, 0, d.GetChars(b, 0, n, c, 0));
                lock (schloss) { roh.Append(t); }
                // Fragen der Konsole an das Terminal beantworten
                if (t.Contains("\x1b[6n")) Senden("\x1b[1;1R");
                if (t.Contains("\x1b[c")) Senden("\x1b[?61c");
            }
        }
        catch (IOException) { }
    }

    public string Roh() { lock (schloss) { return roh.ToString(); } }

    public void Senden(string t)
    {
        byte[] b = new UTF8Encoding(false).GetBytes(t);
        lock (ein) { ein.Write(b, 0, b.Length); ein.Flush(); }
    }

    /// Wartet auf das Ende des Fensters; sonst beendet es nur das selbst gestartete Programm.
    public bool Ende(int ms)
    {
        bool gut = WaitForSingleObject(pi.hProcess, (uint)ms) == 0;
        if (!gut) TerminateProcess(pi.hProcess, 1);
        ClosePseudoConsole(pc);
        leser.Join(5000);
        return gut;
    }
}
'@

# Text des Fensters: Cursorspruenge als Leerzeichen oder Zeilenwechsel, uebrige Steuerfolgen weg
function Get-Text([string]$t) {
    $t = $t -replace '\x1b\][^\x07\x1b]*(\x07|\x1b\\)', ''
    $t = [regex]::Replace($t, '\x1b\[(\d*)C', { param($m) ' ' * [Math]::Max(1, [int]('0' + $m.Groups[1].Value)) })
    $t = $t -replace '\x1b\[[\d;]*H', "`n"
    $t = $t -replace '\x1b\[[0-9;?<>=! ]*([@-~]|$)', ''
    $t -replace '\x1b.?', ''
}

$liste = @(Get-Content -Raw -LiteralPath $Schritte | ConvertFrom-Json | ForEach-Object { $_ })
# Einmal vorab: der erste Aufruf laedt ein Modul, spaeter zaehlt jede Zehntelsekunde
$null = Get-Process -Name 'proxy-goose' -ErrorAction SilentlyContinue
$k = New-Object Konsole 'powershell.exe -NoProfile -NoLogo'
$ab = 0
$fehler = $null
try {
    for ($i = 0; $i -lt $liste.Count; $i++) {
        $s = $liste[$i]
        $uhr = [Diagnostics.Stopwatch]::StartNew()
        $warten = {
            param($was)
            if ($uhr.Elapsed.TotalSeconds -gt $Frist) { throw "Eintrag ${i}: nicht gesehen: $was" }
            Start-Sleep -Milliseconds 20
        }
        if ($s.prozess) {
            while (-not (Get-Process -Name $s.prozess -ErrorAction SilentlyContinue)) { & $warten $s.prozess }
        }
        if ($s.warte) {
            while ($true) {
                $t = Get-Text $k.Roh()
                $m = ([regex]$s.warte).Match($t, [Math]::Min($ab, $t.Length))
                if ($m.Success) { $ab = $m.Index + $m.Length; break }
                & $warten $s.warte
            }
        }
        if ($s.ruhe) {
            $laenge = -1
            $still = [Diagnostics.Stopwatch]::StartNew()
            while ($still.ElapsedMilliseconds -lt $s.ruhe) {
                $neu = $k.Roh().Length
                if ($neu -ne $laenge) { $laenge = $neu; $still.Restart() }
                & $warten 'Ruhe'
            }
        }
        if ($s.sende) {
            $t = $s.sende
            if ($t -match '\{(HASH16|FALSCH)\}') {
                $h = [regex]::Matches((Get-Text $k.Roh()), 'finding sha256: ([0-9a-f]{64})')
                if ($h.Count -eq 0) { throw "Eintrag ${i}: kein Befund im Fenster" }
                $h = $h[$h.Count - 1].Groups[1].Value.Substring(0, 16)
                $anders = if ($h[15] -eq '0') { '1' } else { '0' }
                $t = $t.Replace('{HASH16}', $h).Replace('{FALSCH}', $h.Substring(0, 15) + $anders)
            }
            $k.Senden($t)
        }
        if ($s.keine) {
            while (Get-Process -Name $s.keine -ErrorAction SilentlyContinue) { & $warten "Ende von $($s.keine)" }
        }
    }
    $k.Senden("exit`r")
} catch {
    $fehler = "$_"
}
if (-not $k.Ende(30000) -and -not $fehler) { $fehler = 'das Fenster nahm nach dem letzten Eintrag kein exit an' }
[IO.File]::WriteAllText($Ausgabe, (Get-Text $k.Roh()))
if ($fehler) {
    [Console]::Error.WriteLine($fehler)
    exit 1
}
exit 0
