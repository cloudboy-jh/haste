$ErrorActionPreference='SilentlyContinue'
$ProgressPreference='SilentlyContinue'
[Console]::OutputEncoding=[Text.UTF8Encoding]::new($false)
$key=[Console]::ReadLine()
$cli='C:\Program Files\Compi\compi.exe'
function Compi($id) {
    if (!(Test-Path -LiteralPath $cli -PathType Leaf)) {return}
    if ($id) {
        if ($id -cnotmatch '^[a-zA-Z0-9][a-zA-Z0-9_-]{0,127}$') {return}
        & $cli --json --pane $id pane capture --scope screen --format text
    } else { & $cli --json pane list }
}
$env:COMPI_CONNECT=$null
$env:COMPI_INSTANCE=$null
if ($key -notlike 'inspect:*' -or $key.EndsWith('c')) { $before=Compi }
if ($key -eq 'list') {
    @{before=$before} | ConvertTo-Json -Compress
    exit
}
if ($key.StartsWith('c:')) {
    $text=Compi $key.Substring(2)
    $after=Compi
    @{before=$before;capture=$text;after=$after} | ConvertTo-Json -Compress
    exit
}
$os=Get-CimInstance Win32_OperatingSystem
$drive=Get-CimInstance Win32_LogicalDisk -Filter "DeviceID='$env:SystemDrive'"
$cpu=Get-CimInstance Win32_PerfFormattedData_PerfOS_Processor -Filter "Name='_Total'"
$me=[Security.Principal.WindowsIdentity]::GetCurrent().Name
$apps=@()
$names=foreach ($p in Get-CimInstance Win32_Process) {
    if ($p.ProcessId -eq $PID) {continue}
    $owner=Invoke-CimMethod -InputObject $p -MethodName GetOwner
    if ("$($owner.Domain)\$($owner.User)" -ne $me) {continue}
    $name=[IO.Path]::GetFileNameWithoutExtension($p.Name)
    $process=Get-Process -Id $p.ProcessId
    if (!$process -or $process.ProcessName -ne $name) {continue}
    if ($process.MainWindowHandle.ToInt64()) {$apps+=$name}
    $name
}
@{
    name=$env:COMPUTERNAME
    description=if ($os) { "$($os.Caption -replace '^Microsoft ','') · $([math]::Round($os.TotalVisibleMemorySize/1MB)) GB" }
    cpu=if ($cpu) {[int]$cpu.PercentProcessorTime}
    memory=if ($os.TotalVisibleMemorySize) {[int](100-100*$os.FreePhysicalMemory/$os.TotalVisibleMemorySize)}
    disk=if ($drive.Size) {[int](100-100*$drive.FreeSpace/$drive.Size)}
    processes=@($names | Sort-Object -Unique)
    apps=@($apps | Sort-Object -Unique)
    services=@(Get-Service | Where-Object Status -eq Running | ForEach-Object Name)
    network=@(Get-CimInstance Win32_NetworkAdapter -Filter 'NetConnectionStatus=2' | ForEach-Object Name)
    displays=@(Get-CimInstance -Namespace root/wmi WmiMonitorID | Where-Object Active | ForEach-Object { -join [char[]]($_.UserFriendlyName | Where-Object {$_}) })
    before=$before
} | ConvertTo-Json -Compress
