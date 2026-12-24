#!/usr/bin/env bash
# Lab only, once, after New-LabVm.ps1 -Create: signs the test account in for the first time, starts the lab helper in its
# session, installs Beacon Remote there, pairs it with the local lab server and sets up unattended access. Uses only the
# product's own commands, the ones for a standard account whose administrator installs the services. Afterwards
# deploy-lab.sh and e2e.mjs work as they do for the laptop.
#
# Needs: the lab server (lab-development.ts) and `LAB_HOST=beacon-lab-vm node scripts/lab/tunnel.mjs keep` running,
# REMOTE_DEV_STATE_DIR and BEACON_PRIVATE_DIR set, and LAB_SETUP naming a signed sign-in-media installer.
set -euo pipefail
cd "$(dirname "$0")/../.."
HOST=beacon-lab-vm
export LAB_HOST=$HOST LAB_REMOTE_ROOT="C:/Users/BeaconTest/BeaconLab"
SETUP=${LAB_SETUP:?Set LAB_SETUP to a signed sign-in-media installer}
STATE=${REMOTE_DEV_STATE_DIR:?Enter the workspace first}/lab-development
ACCOUNT=${BEACON_PRIVATE_DIR:?Enter the workspace first}/remote/lab/vm/test-account.json
[[ -f "$SETUP" && -f "$ACCOUNT" ]] || { echo "Missing installer or account file" >&2; exit 2; }

# A PowerShell script on the machine, as its administrator. Standard input is passed on (for the password).
admin() {
  ssh -o BatchMode=yes "$HOST" "powershell -NoProfile -NonInteractive -ExecutionPolicy Bypass -EncodedCommand $(printf '%s' "\$ProgressPreference='SilentlyContinue'; \$ErrorActionPreference='Stop'; $1" | iconv -t UTF-16LE | base64 -w0)" | tr -d '\r'
}
wait_for() { # what, seconds, command...
  local what=$1 end=$((SECONDS + $2)); shift 2
  until "$@" >/dev/null 2>&1; do
    ((SECONDS < end)) || { echo "Timed out waiting for $what" >&2; exit 1; }
    sleep 3
  done
  echo "$what: ready"
}

[[ "$(admin 'hostname')" == BEACON-LAB-VM ]] || { echo "Not the lab machine; nothing changed" >&2; exit 2; }

signed_in() { admin 'if (-not (Get-Process explorer -IncludeUserName -EA SilentlyContinue | Where-Object UserName -like "*\BeaconTest")) { exit 1 }'; }
if ! signed_in; then
  # Windows' own automatic sign-in, for one start only: the password leaves the machine's registry again below.
  node -e 'process.stdout.write(JSON.parse(require("fs").readFileSync(process.argv[1],"utf8").replace(/^\uFEFF/,"")).password)' "$ACCOUNT" |
    admin '
      $password = [Console]::In.ReadToEnd().Trim()
      $key = "HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Winlogon"
      Set-ItemProperty $key AutoAdminLogon "1"; Set-ItemProperty $key DefaultUserName "BeaconTest"
      Set-ItemProperty $key DefaultDomainName $env:COMPUTERNAME; Set-ItemProperty $key DefaultPassword $password
      # No first-sign-in privacy pages: nobody is there to answer them.
      $oobe = "HKLM:\SOFTWARE\Policies\Microsoft\Windows\OOBE"
      New-Item $oobe -Force | Out-Null; Set-ItemProperty $oobe DisablePrivacyExperience 1 -Type DWord
      shutdown.exe /r /t 2 | Out-Null'
  sleep 20
  wait_for "the test account's desktop" 420 signed_in
fi
admin '
  $key = "HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Winlogon"
  Set-ItemProperty $key AutoAdminLogon "0"
  if ((Get-Item $key).GetValueNames() -contains "DefaultPassword") { Remove-ItemProperty $key DefaultPassword }'

admin 'New-Item -ItemType Directory -Force C:\Users\BeaconTest\BeaconLab, C:\Users\BeaconLab\BeaconLab | Out-Null'
scp -q scripts/lab/lab-agent.ps1 scripts/lab/Setup-LabProfile.ps1 "$HOST:C:/Users/BeaconTest/BeaconLab/"
scp -q "$SETUP" "$HOST:C:/Users/BeaconTest/BeaconLab/BeaconRemoteSetup.exe"
# Runs a program in the test account's own session; no password is needed for a signed-in account.
in_session() { # task name, schedule, command
  admin "schtasks.exe /Create /F /TN $1 $2 /IT /RL LIMITED /RU BEACON-LAB-VM\\BeaconTest /TR '$3' | Out-Null; schtasks.exe /Run /TN $1 | Out-Null"
}
in_session BeaconLabAgent '/SC ONLOGON' 'conhost.exe --headless powershell.exe -NoProfile -ExecutionPolicy Bypass -WindowStyle Hidden -File C:\Users\BeaconTest\BeaconLab\lab-agent.ps1'
wait_for "the lab helper" 60 node scripts/lab/lab.mjs ping

machines() { # the paired machine's id
  node --input-type=module -e '
    import { readFileSync } from "node:fs";
    const s = JSON.parse(readFileSync(process.argv[1], "utf8"));
    const r = await fetch(`${s.api}/api/machines`, { headers: { origin: s.origin, cookie: `remote_session=${s.cookie}` } });
    const body = await r.json();
    const list = Array.isArray(body) ? body : body.machines;
    const id = list.find((m) => m.name === "BEACON-LAB-VM")?.id;
    if (!id) process.exit(1);
    console.log(id);' "$STATE/session.json"
}
if ! machines >/dev/null; then
  CODE=$(node -e 'console.log(JSON.parse(require("fs").readFileSync(process.argv[1],"utf8")).code)' "$STATE/pairing.json")
  in_session BeaconLabSetup '/SC ONCE /ST 00:00' "powershell.exe -NoProfile -ExecutionPolicy Bypass -File C:\\Users\\BeaconTest\\BeaconLab\\Setup-LabProfile.ps1 -Code $CODE -Name BEACON-LAB-VM"
  wait_for "the paired computer" 180 machines
fi
ID=$(machines)
wait_for "the user's half of the setup" 60 admin 'if (-not (Select-String -Quiet "^finished" C:\Users\BeaconTest\BeaconLab\user-setup.txt)) { exit 1 }'
admin 'Get-Content C:\Users\BeaconTest\BeaconLab\user-setup.txt'
admin "
  \$sid = (New-Object Security.Principal.NTAccount('BEACON-LAB-VM\\BeaconTest')).Translate([Security.Principal.SecurityIdentifier]).Value
  & 'C:\\Users\\BeaconTest\\AppData\\Local\\Programs\\Beacon Remote\\beacon-remote-agent.exe' unattended-install $ID http://127.0.0.1:3012/ \$sid
  \"services installed: exit \$LASTEXITCODE\"; exit \$LASTEXITCODE"
node scripts/lab/lab.mjs launch "C:/Users/BeaconTest/AppData/Local/Programs/Beacon Remote/beacon-remote-agent.exe" unattended-finish
sleep 5
echo "Set up. LAB_SIGNIN_LOG=C:\\ProgramData\\BeaconRemoteSignIn\\$ID\\supervisor.log"
