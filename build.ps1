# Windows x64, Rust MSVC, Visual Studio C++ Build Tools, and Windows SDK.
$ErrorActionPreference = 'Stop'
Push-Location -LiteralPath $PSScriptRoot
$target = Join-Path $PSScriptRoot 'target'
$tools = Join-Path $target 'build-tools'
$environment = @{
    DOTNET_ROOT = Join-Path $tools 'dotnet'
    DOTNET_CLI_HOME = Join-Path $tools 'cli'
    DOTNET_CLI_TELEMETRY_OPTOUT = '1'
    DOTNET_CLI_WORKLOAD_UPDATE_NOTIFY_DISABLE = '1'
    DOTNET_CLI_DO_NOT_USE_MSBUILD_SERVER = '1'
    DOTNET_NOLOGO = '1'
    NUGET_PACKAGES = Join-Path $tools 'packages'
    NUGET_HTTP_CACHE_PATH = Join-Path $tools 'http-cache'
    NUGET_PLUGINS_CACHE_PATH = Join-Path $tools 'plugins-cache'
    CARGO_HOME = Join-Path $target 'cargo-home'
    CARGO_TARGET_DIR = $target
    PATH = (Join-Path $tools 'dotnet') + ';' + $env:PATH
}
$previous = @{}
$stage = Join-Path $target ('pack-' + [guid]::NewGuid().ToString('N'))
try {
    foreach ($name in $environment.Keys) {
        $previous[$name] = [Environment]::GetEnvironmentVariable($name, 'Process')
        [Environment]::SetEnvironmentVariable($name, $environment[$name], 'Process')
    }

    $version = '10.0.404'
    $dotnet = Join-Path $env:DOTNET_ROOT 'dotnet.exe'
    if (!(Test-Path -LiteralPath (Join-Path $env:DOTNET_ROOT "sdk\$version\dotnet.dll"))) {
        [void](New-Item -ItemType Directory -Force $tools)
        $zip = Join-Path $tools "sdk-$version.zip"
        $expected = '330DDD2665B43CD2E428216A0D8EA1AC7BB19B5434FDC530E62010DC3B52823A620BF95489D628E1ED6F5122401793EE4887CCA4A019122361A1231497F632EE'
        if (!(Test-Path -LiteralPath $zip) -or (Get-FileHash $zip -Algorithm SHA512).Hash -ne $expected) {
            Invoke-WebRequest "https://builds.dotnet.microsoft.com/dotnet/Sdk/$version/dotnet-sdk-$version-win-x64.zip" -UseBasicParsing -OutFile $zip
        }
        if ((Get-FileHash $zip -Algorithm SHA512).Hash -ne $expected) { throw 'SDK checksum mismatch' }
        Expand-Archive -LiteralPath $zip -DestinationPath $env:DOTNET_ROOT -Force
    }
    cargo build --release --locked
    if ($LASTEXITCODE) { throw 'Rust build failed' }
    $project = 'ui/TaskbarKit.Editor.csproj'
    & $dotnet restore $project --locked-mode --disable-build-servers --source https://api.nuget.org/v3/index.json
    if ($LASTEXITCODE) { throw 'Editor restore failed' }
    $editor = Join-Path $stage 'Editor'
    & $dotnet publish $project -c Release --no-restore --disable-build-servers -o $editor
    if ($LASTEXITCODE) { throw 'Editor publish failed' }
    foreach ($item in 'TaskbarKit.Editor.exe','resources.pri','MainWindow.xbf','WidgetCard.xbf','App.xbf') {
        if (!(Test-Path -LiteralPath (Join-Path $editor $item))) { throw "Missing $item" }
    }
    Get-ChildItem -LiteralPath $editor -Filter '*.pdb' -File | Remove-Item
    Copy-Item -LiteralPath (Join-Path $target 'release/TaskbarKit.exe') -Destination $stage
    $archive = Join-Path $target 'TaskbarKit-win-x64.zip'
    Compress-Archive -LiteralPath (Join-Path $stage 'TaskbarKit.exe'),$editor,(Join-Path $PSScriptRoot 'LICENSE') -DestinationPath $archive -Force
    Write-Output $archive
}
finally {
    if (Test-Path -LiteralPath $stage) {
        $resolved = (Resolve-Path -LiteralPath $stage).Path
        if ((Split-Path -Parent $resolved) -eq $target -and (Split-Path -Leaf $resolved) -match '^pack-[0-9a-f]{32}$') {
            Remove-Item -LiteralPath $resolved -Recurse -Force
        }
    }
    foreach ($name in $previous.Keys) {
        [Environment]::SetEnvironmentVariable($name, $previous[$name], 'Process')
    }
    Pop-Location
}
