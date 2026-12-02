$ErrorActionPreference = 'Stop'
$env:PSModulePath = "$PSHOME\Modules"
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
trap {
    [Console]::Error.WriteLine($_.Exception.GetBaseException().Message)
    exit 1
}

function Install-SensorWorker($source, $directory, $sid) {
    $hash = (Get-FileHash -LiteralPath $source -Algorithm SHA256).Hash
    $worker = [IO.Path]::Combine($directory, "TaskbarKit.Sensor-$sid-$hash.exe")
    if (-not [IO.File]::Exists($worker)) {
        $staging = [IO.Path]::Combine($directory, [IO.Path]::GetRandomFileName())
        try {
            [IO.File]::Copy($source, $staging)
            [IO.File]::Move($staging, $worker)
        } finally {
            [IO.File]::Delete($staging)
        }
    }
    return $worker
}

$identity = [Security.Principal.WindowsIdentity]::GetCurrent()
$sid = $identity.User.Value
if (-not ([Security.Principal.WindowsPrincipal]::new($identity)).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
    if ($env:TASKBARKIT_LANGUAGE -ne 'ru') { throw 'Administrator privileges are required to configure sensors.' }
    throw 'Для настройки датчиков нужны права администратора.'
}
$service = New-Object -ComObject 'Schedule.Service'
$service.Connect()
$folder = $service.GetFolder('\')
$directory = [IO.Path]::Combine([Environment]::GetFolderPath('ProgramFiles'), 'TaskbarKit Sensors')
[void][IO.Directory]::CreateDirectory($directory)
$taskName = "TaskbarKit Sensors $sid"
$lockPath = [IO.Path]::Combine($directory, "$sid.setup")
$deadline = [DateTime]::UtcNow.AddSeconds(15)
while ($true) {
    try {
        $lock = [IO.File]::Open($lockPath, 'OpenOrCreate', 'ReadWrite', 'None')
        break
    } catch [IO.IOException] {
        if (($_.Exception.GetBaseException().HResult -band 0xffff) -ne 32 -or [DateTime]::UtcNow -ge $deadline) { throw }
        Start-Sleep -Milliseconds 100
    }
}
try {
    $worker = Install-SensorWorker $env:TASKBARKIT_SENSOR_SOURCE $directory $sid
    $definition = $service.NewTask(0)
    $definition.RegistrationInfo.Description = 'TaskbarKit hardware sensor reader'
    $definition.Principal.UserId = $sid
    $definition.Principal.LogonType = 3
    $definition.Principal.RunLevel = 1
    $definition.Settings.DisallowStartIfOnBatteries = $false
    $definition.Settings.StopIfGoingOnBatteries = $false
    $definition.Settings.ExecutionTimeLimit = 'PT0S'
    $definition.Settings.MultipleInstances = 3 # StopExisting when switching to the new executable.
    $action = $definition.Actions.Create(0)
    $action.Path = $worker
    $action.WorkingDirectory = $directory
    $action.Arguments = '--sensor-worker'
    $acl = "O:BAG:BAD:P(A;;GA;;;SY)(A;;GA;;;BA)(A;;GRGX;;;$sid)"
    $task = $folder.RegisterTaskDefinition($taskName,$definition,6,$sid,$null,3,$acl)
    [void]$task.Run($null)

    # Older workers can still be releasing their executable. Retry cleanup on the next setup.
    foreach ($file in [IO.Directory]::EnumerateFiles($directory, "TaskbarKit.Sensor-$sid*.exe")) {
        if ($file -ne $worker -and [IO.Path]::GetFileName($file) -match "^TaskbarKit\.Sensor-$sid(-[0-9a-f]{64})?\.exe$") {
            try { [IO.File]::Delete($file) } catch [IO.IOException] {} catch [UnauthorizedAccessException] {}
        }
    }
} finally {
    $lock.Dispose()
}
