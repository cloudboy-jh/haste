$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
function Require($ok) { if (!$ok) { throw 'Cannot verify this operation' } }
function Reply($value) { ConvertTo-Json -Compress -InputObject $value }
function Check-Directory($path) {
    $dir = Get-Item -Force -LiteralPath $path
    Require ($dir.PSIsContainer -and !($dir.Attributes -band [IO.FileAttributes]::ReparsePoint))
}
function Check-Signed($file) {
    $signature = Get-AuthenticodeSignature -LiteralPath $file
    Require ($signature.Status -eq 'Valid')
    Require ($publishers -contains $signature.SignerCertificate.GetNameInfo('SimpleName', $false))
    $info = [Diagnostics.FileVersionInfo]::GetVersionInfo($file)
    Require ($info.ProductVersion -match '^[0-9]+(?:\.[0-9]+)+')
    return $Matches[0]
}
function Invoke-WinGet {
    $out = & $winget @args
    Require ($LASTEXITCODE -eq 0)
    return $out
}
Require ([Environment]::OSVersion.Platform -eq 'Win32NT')
$user = [Security.Principal.WindowsIdentity]::GetCurrent()
$principal = New-Object Security.Principal.WindowsPrincipal($user)
Require (!$principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator))
$guid = (Get-ItemProperty -LiteralPath 'HKLM:\SOFTWARE\Microsoft\Cryptography').MachineGuid
$hash = [Security.Cryptography.SHA256]::Create().ComputeHash([Text.Encoding]::UTF8.GetBytes($guid + ':' + $user.User.Value))
$identity = [BitConverter]::ToString($hash).Replace('-', '')
$portable = $p.package -eq 'Blender'
if ($portable) {
    Require ($env:PROCESSOR_ARCHITECTURE -eq 'AMD64')
    $name = 'Blender'
    $exe = 'blender.exe'
    $publishers = @('Stichting Blender Foundation', 'Blender Foundation')
} else {
    $app = Get-AppxPackage -Name Microsoft.DesktopAppInstaller
    Require ($app.PackageFamilyName -eq 'Microsoft.DesktopAppInstaller_8wekyb3d8bbwe')
    $winget = Join-Path $app.InstallLocation 'winget.exe'
    Require ([IO.File]::Exists($winget))
    if ($p.package -eq 'Microsoft.VisualStudioCode') {
        $name = 'Visual Studio Code'
        $exe = 'Code.exe'
        $publishers = @('Microsoft Corporation')
    } else {
        Require ($p.package -eq 'Mozilla.Firefox')
        $name = 'Firefox'
        $exe = 'firefox.exe'
        $publishers = @('Mozilla Corporation')
    }
}
if ($p.action -eq 'probe') { Reply $identity; return }
Require ($identity -eq $p.identity)
$path = [Environment]::GetFolderPath('UserProfile')
Require ($path -match '^[a-z]:\\')
Check-Directory $path
Require ($p.folder[0] -in @('Programs','Desktop','Documents','Downloads'))
$parts = @($p.folder)
if ($parts[0] -eq 'Programs') { $parts = @('AppData','Local') + $parts }
foreach ($part in $parts) {
    Require ($part -match '^[a-z0-9 _-]{1,48}$' -and $part -notmatch '^(con|nul|prn|aux|com[0-9]|lpt[0-9])$')
    $path = Join-Path $path $part
    if ($p.action -ne 'list' -and $part -eq 'Programs' -and ![IO.Directory]::Exists($path)) {
        $null = [IO.Directory]::CreateDirectory($path)
    }
    Check-Directory $path
}
if ($p.action -eq 'list') {
    $folders = @(Get-ChildItem -LiteralPath $path -Directory | Where-Object {
        !($_.Attributes -band [IO.FileAttributes]::ReparsePoint) -and $_.Name -match '^[a-z0-9 _-]{1,48}$'
    } | Select-Object -First 100 -ExpandProperty Name)
    Reply $folders
    return
}
Require ($p.action -in @('download','install'))
$install = $p.action -eq 'install'
$target = Join-Path $path $name
if ($install) { Require (!(Test-Path -LiteralPath $target)) }
$stage = Join-Path $path ('.haste-' + [Guid]::NewGuid().ToString('N'))
$null = New-Item -ItemType Directory -Path $stage
try {
    if ($portable) {
        [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
        $base = 'https://download.blender.org/release/Blender4.5/'
        $index = (Invoke-WebRequest -UseBasicParsing -MaximumRedirection 0 -Uri $base).Content
        $patch = [regex]::Matches($index, 'blender-4\.5\.(\d{1,4})\.sha256') |
            ForEach-Object { [int]$_.Groups[1].Value } | Sort-Object -Descending | Select-Object -First 1
        Require ($null -ne $patch)
        $release = "blender-4.5.$patch"
        $archive = "$release-windows-x64.zip"
        $sum = (Invoke-WebRequest -UseBasicParsing -MaximumRedirection 0 -Uri "$base$release.sha256").Content
        if ($sum -is [byte[]]) { $sum = [Text.Encoding]::ASCII.GetString($sum) }
        Require ($sum -match ('(?m)^([a-f0-9]{64})\s+\*?' + [regex]::Escape($archive) + '\s*$'))
        $expected = $Matches[1]
        $zip = Join-Path $stage $archive
        Invoke-WebRequest -UseBasicParsing -MaximumRedirection 0 -Uri "$base$archive" -OutFile $zip
        Require ((Get-FileHash -Algorithm SHA256 -LiteralPath $zip).Hash -eq $expected)
        Add-Type -AssemblyName System.IO.Compression.FileSystem
        [IO.Compression.ZipFile]::ExtractToDirectory($zip, $stage)
        $source = Join-Path $stage "$release-windows-x64"
        $version = Check-Signed (Join-Path $source $exe)
        Require ($version -eq "4.5.$patch" -or $version.StartsWith("4.5.$patch."))
        if ($install) { [IO.Directory]::Move($source, $target) }
        else { [IO.File]::Move($zip, (Join-Path $path $archive)) }
    } else {
        $source = (Invoke-WinGet source export --name winget | Out-String) | ConvertFrom-Json
        Require ($source.Name -eq 'winget' -and $source.Arg -eq 'https://cdn.winget.microsoft.com/cache')
        Require ($source.Identifier -eq 'Microsoft.Winget.Source_8wekyb3d8bbwe')
        $flags = @('--source','winget','--id',$p.package,'--exact','--disable-interactivity','--accept-package-agreements','--accept-source-agreements')
        if ($install) {
            $null = Invoke-WinGet install @flags --scope user --silent --no-upgrade --location $target
        } else {
            $null = Invoke-WinGet download @flags --download-directory $stage --skip-dependencies
            $files = @(Get-ChildItem -LiteralPath $stage -File -Filter '*.exe')
            Require ($files.Count -eq 1)
            $version = Check-Signed $files[0].FullName
            [IO.File]::Move($files[0].FullName, (Join-Path $path "$name installer.exe"))
        }
    }
    if ($install) {
        Check-Directory $target
        $version = Check-Signed (Join-Path $target $exe)
    }
    Reply $version
} finally {
    if ([IO.Directory]::Exists($stage)) { [IO.Directory]::Delete($stage, $true) }
}
