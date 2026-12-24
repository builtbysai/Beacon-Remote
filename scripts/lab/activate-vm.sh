#!/usr/bin/env bash
# Lab only, once, after New-LabVm.ps1 -Create: the evaluation Windows starts out expired (and shuts down every hour) until
# it is activated online, and the machine has no internet. This opens a path to Microsoft's activation servers only,
# through the SSH connection, for the length of the activation. The evaluation then lasts 90 days.
set -euo pipefail
cd "$(dirname "$0")"
node activation-proxy.mjs &
proxy=$!
trap 'kill $proxy 2>/dev/null || true' EXIT
sleep 1
ssh -o BatchMode=yes -o ExitOnForwardFailure=yes -R 127.0.0.1:3129:127.0.0.1:3129 beacon-lab-vm \
  'netsh winhttp set proxy 127.0.0.1:3129 >nul & cscript //nologo C:\Windows\System32\slmgr.vbs /ato & netsh winhttp reset proxy >nul & cscript //nologo C:\Windows\System32\slmgr.vbs /xpr'
