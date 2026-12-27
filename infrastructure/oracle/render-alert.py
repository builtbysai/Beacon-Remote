"""Render a server alert in the same layout as the account emails (apps/backend/src/statement-mail.ts).

Reads no credentials and sends nothing. There is no button: nothing on the site shows the server's health.
"""
import html
import json
import sys

sys.stdin.reconfigure(encoding="utf-8")
TONE = {"alert": "#ffe0d8", "go": "#dde8ff"}
FONT = "'Atkinson Hyperlegible Next',Verdana,Arial,sans-serif"


def render(sender, recipient, subject, tone, title, logo, body):
    body = body.strip()
    details, _, note = body.partition("\n\n")
    lines = "<br>\n".join(html.escape(line) for line in details.splitlines())
    closing = html.escape(note).replace("\n", "<br>\n")
    say = html.escape(title)
    return {
        "from": sender,
        "to": [recipient],
        "subject": subject,
        "text": f"{title}\n\n{body}\n\nBeacon Remote server\n",
        "html": f'''<!doctype html><html lang="en"><head>
<meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<meta name="color-scheme" content="light dark"><meta name="supported-color-schemes" content="light dark"><title>{html.escape(subject)}</title>
<style>:root{{color-scheme:light dark}}@media(prefers-color-scheme:dark){{.page{{background:#121214!important;color:#f4f2ed!important}}.alert{{background:#3a1e19!important}}.go{{background:#172544!important}}.ink{{color:#f4f2ed!important}}.soft{{color:#a6a39b!important}}}}</style></head>
<body class="page" style="margin:0;padding:0;background:#ffffff;color:#17171a;font-family:{FONT}">
<table role="presentation" class="page" width="100%" cellpadding="0" cellspacing="0" style="background:#ffffff">
<tr><td class="{tone}" align="center" bgcolor="{TONE[tone]}" style="background:{TONE[tone]}"><table role="presentation" width="100%" cellpadding="0" cellspacing="0" style="max-width:560px"><tr><td align="left" style="padding:28px 24px 32px">
<table role="presentation" cellpadding="0" cellspacing="0"><tr><td><img src="{html.escape(logo)}" alt="" width="52" height="52" style="display:block;border:0;border-radius:14px"></td><td class="ink" style="padding-left:12px;font-size:15px;font-weight:bold;color:#17171a">Beacon Remote</td></tr></table>
<h1 class="ink" style="margin:28px 0 0;font-size:36px;line-height:1.08;letter-spacing:-.02em;font-weight:800;color:#17171a;overflow-wrap:anywhere">{say}</h1>
</td></tr></table></td></tr>
<tr><td align="center"><table role="presentation" width="100%" cellpadding="0" cellspacing="0" style="max-width:560px"><tr><td class="ink" align="left" style="padding:22px 24px 28px;font-size:15px;line-height:1.6;color:#17171a;overflow-wrap:anywhere">
{lines}<p style="margin:14px 0 0">{closing}</p>
<p class="soft" style="margin:28px 0 0;font-size:13px;line-height:1.5;color:#66645e">Sent because you look after the Beacon Remote server.</p>
</td></tr></table></td></tr></table></body></html>''',
    }


if __name__ == "__main__":
    if len(sys.argv) != 7 or sys.argv[4] not in TONE:
        raise SystemExit(
            "usage: render-alert.py <sender> <recipient> <subject> <alert|go> <title> <logo url>; body on stdin"
        )
    print(json.dumps(render(*sys.argv[1:], sys.stdin.read())))
