# The running executable is locked on Windows. Validate before acknowledging
# the handoff, then wait for that exact process before replacing its file.
$ErrorActionPreference = 'Stop'
$parent = Get-Process -Id ([int]$env:HASTE_UPDATE_PARENT)
$live = $env:HASTE_UPDATE_LIVE
$staged = $env:HASTE_UPDATE_STAGED
$expected = $env:HASTE_UPDATE_SHA256
$folder = [IO.Path]::GetDirectoryName($staged)
$backup = [IO.Path]::Combine($folder, 'previous.exe')
if ($parent.Path -ne $live) { exit 1 }
$original = (Get-FileHash -LiteralPath $live -Algorithm SHA256).Hash
function Verify-Staged {
    foreach ($item in @($live, $folder, $staged)) {
        if ((Get-Item -LiteralPath $item).Attributes -band [IO.FileAttributes]::ReparsePoint) { throw 'Moved' }
    }
    if ((Get-FileHash -LiteralPath $staged -Algorithm SHA256).Hash -ne $expected) { throw 'Changed' }
}
Verify-Staged
$old = Get-AuthenticodeSignature -LiteralPath $live
$new = Get-AuthenticodeSignature -LiteralPath $staged
if ($new.Status -notin @('Valid', 'NotSigned') -or
    ($old.Status -ne 'NotSigned' -and ($new.Status -ne 'Valid' -or
        $new.SignerCertificate.Subject -ne $old.SignerCertificate.Subject))) {
    [Console]::WriteLine('publisher')
    exit 1
}
# Preserve the Internet zone through the handoff. ShellExecute, not a raw
# CreateProcess, lets Windows apply its normal downloaded-app checks.
function Mark-Download($path) {
    Set-Content -LiteralPath $path -Stream Zone.Identifier -Encoding ASCII -Value @('[ZoneTransfer]', 'ZoneId=3')
}
function Open-Haste {
    $start = New-Object System.Diagnostics.ProcessStartInfo
    $start.FileName = $live
    $start.Arguments = 'app'
    $start.UseShellExecute = $true
    $start.WindowStyle = 'Hidden'
    $start.Verb = 'open'
    $process = [Diagnostics.Process]::Start($start)
    if (!$process -or $process.WaitForExit(1500)) { throw 'Start failed' }
}
Mark-Download $staged
$null = $parent.Handle
$env:HASTE_UPDATE_PARENT = $env:HASTE_UPDATE_LIVE = $env:HASTE_UPDATE_STAGED = $env:HASTE_UPDATE_SHA256 = $null
[Console]::WriteLine('ready')
if (!$parent.WaitForExit(30000)) { exit 1 }
try {
    Verify-Staged
    if ((Get-FileHash -LiteralPath $live -Algorithm SHA256).Hash -ne $original) { throw 'Another installation won' }
    # Only the verified, disconnected host for this profile may be stopped.
    $stop = New-Object System.Diagnostics.ProcessStartInfo
    $stop.FileName = $live
    $stop.Arguments = 'host --stop'
    $stop.UseShellExecute = $false
    $stop.CreateNoWindow = $true
    $stop.RedirectStandardOutput = $true
    $hostProcess = [Diagnostics.Process]::Start($stop)
    if (!$hostProcess.WaitForExit(10000) -or $hostProcess.ExitCode -ne 0) { throw 'Haste host still running' }
    Verify-Staged
    if ((Get-FileHash -LiteralPath $live -Algorithm SHA256).Hash -ne $original) { throw 'Another installation won' }
    [IO.File]::Replace($staged, $live, $backup)
    Mark-Download $live
    if ((Get-FileHash -LiteralPath $live -Algorithm SHA256).Hash -ne $expected) { throw 'Changed' }
    Open-Haste
} catch {
    if ([IO.File]::Exists($backup)) {
        if ([IO.File]::Exists($live)) { [IO.File]::Replace($backup, $live, $staged) }
        else { [IO.File]::Move($backup, $live) }
    }
    if ((Get-FileHash -LiteralPath $live -Algorithm SHA256).Hash -ne $original) { exit 1 }
    $env:HASTE_UPDATE_ROLLBACK = '1'
    Open-Haste
}
# Never recursively remove an installation directory or follow its contents.
[IO.File]::Delete($staged)
[IO.File]::Delete($backup)
[IO.Directory]::Delete($folder)
