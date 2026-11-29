# Lab SSH watchdog: OpenSSH can be running yet never send its greeting (seen after a cold boot), which blocks every
# login. Run as SYSTEM at startup and every 5 minutes: if port 22 on this computer does not greet within 10 seconds,
# restart sshd. Each restart is logged beside this script.
$log = Join-Path $PSScriptRoot 'ssh-watchdog.log'
function Test-Greeting {
    try {
        $client = New-Object Net.Sockets.TcpClient
        $connect = $client.BeginConnect('127.0.0.1', 22, $null, $null)
        if (-not $connect.AsyncWaitHandle.WaitOne(5000)) { return $false }
        $client.EndConnect($connect)
        $stream = $client.GetStream()
        $stream.ReadTimeout = 10000
        $buffer = New-Object byte[] 64
        $read = $stream.Read($buffer, 0, $buffer.Length)
        return ($read -gt 0 -and [Text.Encoding]::ASCII.GetString($buffer, 0, $read).StartsWith('SSH-'))
    } catch {
        return $false
    } finally {
        if ($client) { $client.Close() }
    }
}
if ((Get-Service sshd).Status -ne 'Running') {
    Start-Service sshd
    Add-Content $log "$(Get-Date -Format s) sshd was stopped; started"
} elseif (-not (Test-Greeting)) {
    Restart-Service sshd -Force
    Add-Content $log "$(Get-Date -Format s) sshd did not greet; restarted"
}
