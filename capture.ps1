param([string[]]$Screens, [string]$Executable="$env:CARGO_TARGET_DIR\release\nivo.exe")
$ErrorActionPreference='Stop'
$folder=Join-Path $PWD 'renders'
New-Item $folder -ItemType Directory -Force | Out-Null
foreach ($screen in $screens) {
 $argsList=@('--smoke')
 if($screen -ne 'profiles'){$argsList += @(($screen -split '_') | ForEach-Object {"--$_"})}
 $start=Get-Date
 $process=Start-Process -FilePath $Executable -WindowStyle Hidden -WorkingDirectory $folder -ArgumentList $argsList -PassThru
 if (!$process.WaitForExit(60000) -or $process.ExitCode -ne 0) {throw "Render $screen failed"}
 $render=Get-Item (Join-Path $folder 'preview.png')
 if($render.LastWriteTime -lt $start.AddSeconds(-1)){throw "No new render"}
 Move-Item -LiteralPath $render.FullName -Destination (Join-Path $folder "$screen.png") -Force
}
