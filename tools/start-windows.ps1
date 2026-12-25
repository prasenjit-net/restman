# Starts the desktop app and fails unless its window opens and stays open.
# Usage: tools/start-windows.ps1 path\to\restman.exe screenshot.png
param([string]$Exe, [string]$Screenshot)
$ErrorActionPreference = 'Stop'

# Runners have the Visual C++ runtime, users may not.
$bytes = [System.IO.File]::ReadAllBytes((Resolve-Path $Exe))
$text = [System.Text.Encoding]::ASCII.GetString($bytes)
if ($text -match '(VCRUNTIME|MSVCP)\d+(_\d)?\.dll') {
    throw "$Exe needs $($Matches[0]), which Windows does not come with"
}

$app = Start-Process -FilePath $Exe -PassThru
try {
    $deadline = (Get-Date).AddSeconds(60)
    do {
        Start-Sleep -Milliseconds 500
        $app.Refresh()
        if ($app.HasExited) { throw "It ended with exit code $($app.ExitCode)" }
    } until ($app.MainWindowTitle -eq 'Restman' -or (Get-Date) -gt $deadline)
    Start-Sleep -Seconds 5
    $app.Refresh()

    Add-Type -AssemblyName System.Windows.Forms, System.Drawing
    $area = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
    $image = New-Object System.Drawing.Bitmap $area.Width, $area.Height
    $graphics = [System.Drawing.Graphics]::FromImage($image)
    $graphics.CopyFromScreen($area.Location, [System.Drawing.Point]::Empty, $area.Size)
    $image.Save([System.IO.Path]::GetFullPath($Screenshot, $PWD.Path))

    if ($app.HasExited) { throw "It ended with exit code $($app.ExitCode)" }
    if ($app.MainWindowTitle -ne 'Restman') { throw "No window opened: '$($app.MainWindowTitle)'" }
    # The message about a failure has the same title, but is not resizable.
    Add-Type -Namespace Native -Name Window -MemberDefinition '[DllImport("user32.dll")] public static extern int GetWindowLong(IntPtr window, int index);'
    if (-not ([Native.Window]::GetWindowLong($app.MainWindowHandle, -16) -band 0x00040000)) {
        throw 'It shows a message instead of its window; see the screenshot'
    }
    if (-not $app.Responding) { throw 'The window does not respond' }
    Write-Host 'The window is open.'
} finally {
    if (-not $app.HasExited) { $app.Kill() }
}
