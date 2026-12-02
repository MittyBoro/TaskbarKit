# Read storage and optional DIMM sensors on the hardware worker.
$env:PSModulePath = "$PSHOME\Modules"
$ErrorActionPreference = 'SilentlyContinue'
[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false)
$disks = foreach ($drive in Get-PhysicalDisk | Sort-Object DeviceId) {
    $kind = [string]$drive.MediaType
    if ($kind -notin 'SSD','HDD') { continue }
    $volumes = @(Get-Disk -Number $drive.DeviceId | Get-Partition | Get-Volume |
        Where-Object { $_.FileSystem -and $_.Size -gt 0 -and $null -ne $_.SizeRemaining } |
        Sort-Object UniqueId -Unique)
    $total = $free = $null
    if ($volumes.Count) {
        $total = [uint64]0
        $free = [uint64]0
        foreach ($volume in $volumes) {
            $total += $volume.Size
            $free += $volume.SizeRemaining
        }
    }
    $counter = $drive | Get-StorageReliabilityCounter
    [pscustomobject]@{ id = [string]$drive.UniqueId; kind = $kind.ToLowerInvariant()
        name = "$($drive.FriendlyName) ($($drive.DeviceId))"; total = $total; free = $free
        temperature = $counter.Temperature }
}
$dimms = Get-CimInstance -Namespace root/LibreHardwareMonitor -ClassName Sensor -Filter "SensorType='Temperature'" |
    Where-Object { $_.Identifier -match '^/(ram|memory|dimm)/' -or $_.Name -match '\b(DIMM|DDR[345])\b' }
@{ disks = @($disks | Where-Object { $_ }); ram = ($dimms.Value | Measure-Object -Maximum).Maximum } |
    ConvertTo-Json -Depth 3 -Compress
