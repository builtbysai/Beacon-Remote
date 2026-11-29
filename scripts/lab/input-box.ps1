# A plain Windows text box for the lab input check (e2e.mjs --input with LAB_INPUT_TARGET=box). It saves what was
# typed to the given file several times a second, UTF-8, so the check reads exactly what Windows delivered without an
# editor's own text handling in between. Runs in the test account's session through the lab helper.
param([Parameter(Mandatory)][string]$Path)
Add-Type -AssemblyName System.Windows.Forms
Add-Type -AssemblyName System.Drawing
$form = New-Object System.Windows.Forms.Form
$form.Text = 'beacon-input-box'
$form.Width = 1100
$form.Height = 320
$form.StartPosition = 'CenterScreen'
$box = New-Object System.Windows.Forms.TextBox
$box.Multiline = $true
$box.Dock = 'Fill'
$box.Font = New-Object System.Drawing.Font('Segoe UI', 16)
$form.Controls.Add($box)
$timer = New-Object System.Windows.Forms.Timer
$timer.Interval = 250
$timer.Add_Tick({ [IO.File]::WriteAllText($Path, $box.Text, (New-Object System.Text.UTF8Encoding($false))) })
$timer.Start()
$form.Add_Shown({ $form.Activate(); $box.Focus() })
[void][System.Windows.Forms.Application]::Run($form)
