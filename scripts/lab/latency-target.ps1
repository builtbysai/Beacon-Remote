# A latency-run target on the lab laptop: a full-screen window that turns black or white on every key press (modifier
# keys alone do nothing) and repaints at once. Its own drawing takes one frame, so `e2e.mjs --latency --fast-target`
# measures Beacon's path rather than how long an application such as Notepad takes to redraw. Closes itself after five
# minutes. Started in BeaconTest's session by the lab helper; it reads and writes nothing.
# -TopMost keeps it above every other window (this-pc.mjs, on the computer the run itself is started from).
param([switch]$TopMost)
Add-Type -AssemblyName System.Windows.Forms
Add-Type -AssemblyName System.Drawing
$form = New-Object Windows.Forms.Form
$form.Text = 'beacon-latency (fast target)'
# Sized rather than maximised: bringing it to the front (lab.mjs focus) restores a maximised window to a small one.
$form.FormBorderStyle = 'None'
$form.StartPosition = 'Manual'
$form.Bounds = [Windows.Forms.Screen]::PrimaryScreen.Bounds
$form.Add_Shown({ $form.Activate() })
$form.BackColor = [Drawing.Color]::White
$form.KeyPreview = $true
$form.TopMost = $TopMost
$form.Add_KeyDown({
        param($sender, $key)
        if ($key.KeyCode -in 'ControlKey', 'ShiftKey', 'Menu', 'LWin', 'RWin') { return }
        $sender.BackColor = if ($sender.BackColor.ToArgb() -eq [Drawing.Color]::White.ToArgb()) {
            [Drawing.Color]::Black
        } else {
            [Drawing.Color]::White
        }
        $sender.Refresh()
    })
$timer = New-Object Windows.Forms.Timer
$timer.Interval = 300000
$timer.Add_Tick({ $form.Close() })
$timer.Start()
[void]$form.ShowDialog()
