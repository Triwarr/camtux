# Opens CamTux's window for choosing an area on the screen, as a user would, and
# looks at the screen: it has to be there, in front, and CamTux has to survive.
param([string]$exe)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
Add-Type -Name Front -Namespace Try -MemberDefinition '[DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow(); [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint p); [DllImport("user32.dll")] public static extern IntPtr WindowFromPoint(System.Drawing.Point p);' -ReferencedAssemblies System.Drawing.Primitives, System.Drawing.Common
function Owner($h) { $id = 0; [void][Try.Front]::GetWindowThreadProcessId($h, [ref]$id); $id }
$said = "$PWD/try-area.txt"
Remove-Item $said -ErrorAction SilentlyContinue
# (another program that is in use: ours has to come before it)
$other = Start-Process notepad -PassThru
Start-Sleep -Seconds 3
$env:CAMTUX_REC_TEST = '1'
$env:CAMTUX_TRY_AREA = $said
$p = Start-Process $exe -ArgumentList '--new-window' -PassThru
[string]$now = ''
for ($i = 0; $i -lt 60 -and $now -notlike 'shown*' -and $now -ne 'refused'; $i++) {
  Start-Sleep -Milliseconds 500
  if ($p.HasExited) { Get-Content "$env:LOCALAPPDATA\camtux\*.log", "$env:LOCALAPPDATA\camtux\*\*.log" -ErrorAction SilentlyContinue | Select-Object -Last 30; Write-Error "CamTux ended while an area was chosen ($($p.ExitCode))" }
  $now = Get-Content $said -Raw -ErrorAction SilentlyContinue
}
$b = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
$bmp = New-Object System.Drawing.Bitmap $b.Width, $b.Height
[System.Drawing.Graphics]::FromImage($bmp).CopyFromScreen($b.Location, [System.Drawing.Point]::Empty, $b.Size)
$bmp.Save("$PWD/try-area.png")
$small = New-Object System.Drawing.Bitmap $bmp, 960, ([int]($b.Height * 960 / $b.Width))
$ms = New-Object System.IO.MemoryStream
$small.Save($ms, [System.Drawing.Imaging.ImageFormat]::Jpeg)
$s64 = [Convert]::ToBase64String($ms.ToArray())
Write-Output "=== SHOT area BEGIN"
for ($i = 0; $i -lt $s64.Length; $i += 4000) { Write-Output $s64.Substring($i, [Math]::Min(4000, $s64.Length - $i)) }
Write-Output "=== SHOT area END"
if ($now -ne 'shown') { # (Enter and Esc have to work there, too)
  Write-Error "the area can't be chosen on the screen: '$now'" }
# the frame is drawn in red, at 100, 100: so it is in front
$red = 0
foreach ($x in 150..450) { foreach ($y in 98..102) { $c = $bmp.GetPixel($x, $y); if ($c.R -gt 180 -and $c.G -lt 110 -and $c.B -lt 110) { $red++ } } }
Write-Output "it says: $now"
Write-Output "red pixels on the frame's edge: $red"
if ($red -lt 100) { Write-Error "the frame isn't to be seen: something is in front of it" }
# it is what the keyboard and the mouse reach, also where the taskbar was
$keys = Owner ([Try.Front]::GetForegroundWindow())
$bar = Owner ([Try.Front]::WindowFromPoint([System.Drawing.Point]::new($b.Width / 2, $b.Height - 10)))
Write-Output "CamTux is $($p.Id); the keyboard goes to $keys, a click on the taskbar's place to $bar"
if ($keys -ne $p.Id) { Write-Error "the keyboard goes to another program" }
if ($bar -ne $p.Id) { Write-Error "the taskbar is in front of it" }
[System.Windows.Forms.SendKeys]::SendWait('{ESC}')
for ($i = 0; $i -lt 40 -and (Get-Content $said -Raw) -notlike 'closed*'; $i++) { Start-Sleep -Milliseconds 500 }
Start-Sleep -Seconds 2
if ((Get-Content $said -Raw) -ne 'closed' -or $p.HasExited) { Write-Error "Esc didn't close it, or CamTux didn't go on: $(Get-Content $said -Raw)" }
Stop-Process -Id $p.Id
Stop-Process -Id $other.Id -ErrorAction SilentlyContinue
$env:CAMTUX_TRY_AREA = ''
$env:CAMTUX_REC_TEST = ''
Write-Output "An area can be chosen on the screen."
