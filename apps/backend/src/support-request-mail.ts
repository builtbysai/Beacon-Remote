import { escapeHtml, MAIL_LOGO } from "./statement-mail.js";

type SupportRequest = {
  subject: string;
  message: string;
  email: string;
  details?: string;
};

/** Operator-only notification. No action links or user-supplied image URLs. */
export function supportRequestHtml(request: SupportRequest): string {
  const e = escapeHtml;
  // The form can send multiple lines. Preserve them without interpolating HTML.
  const body = e(request.message).replace(/\r\n|\r|\n/g, "<br>");
  const detailsRow = request.details
    ? `<tr><td class="soft" style="width:35%;font-size:13px;line-height:19px;color:#5e6775;padding:7px 11px 7px 0;vertical-align:top">Details</td><td class="ink" style="font-size:14px;line-height:19px;color:#19202a;padding:7px 0;vertical-align:top;overflow-wrap:anywhere;word-break:break-word">${e(request.details)}</td></tr>`
    : "";
  return `<!doctype html>
<html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><meta name="color-scheme" content="light dark"><meta name="supported-color-schemes" content="light dark"><title>${e(request.subject)}</title>
<style>:root{color-scheme:light dark}
@media(prefers-color-scheme:dark){.page{background:#161a20!important;color:#edf0f3!important}.ink{color:#edf0f3!important}.soft{color:#b0bac9!important}.rule{border-color:#38404b!important}}
[data-ogsc] .page{background:#161a20!important;color:#edf0f3!important}[data-ogsc] .ink{color:#edf0f3!important}[data-ogsc] .soft{color:#b0bac9!important}[data-ogsc] .rule{border-color:#38404b!important}</style></head>
<body class="page" style="margin:0;padding:0;background:#ffffff;color:#19202a;font-family:Arial,sans-serif">
<table role="presentation" width="100%" cellpadding="0" cellspacing="0" class="page" style="background:#fff"><tr><td align="center">
<!--[if mso]><table role="presentation" width="520"><tr><td><![endif]-->
<table role="presentation" width="100%" cellpadding="0" cellspacing="0" class="page" style="max-width:520px;background:#fff;color:#19202a;font-family:Arial,sans-serif"><tr><td align="left" style="padding:25px 24px 20px">
<table role="presentation" cellpadding="0" cellspacing="0"><tr><td><img src="https://remote.builtbysai.com${MAIL_LOGO}" alt="" width="32" height="32" style="display:block;border:0"></td><td class="ink" style="font-size:15px;font-weight:600;color:#19202a;padding-left:9px">Beacon Remote</td></tr></table>
<h1 class="ink" style="margin:24px 0 10px;font-size:28px;line-height:1.14;letter-spacing:-.5px;font-weight:700;color:#19202a">New support request</h1>
<p class="ink" style="margin:0;font-size:16px;line-height:1.5;font-weight:600;color:#19202a;overflow-wrap:anywhere;word-break:break-word">${body}</p>
<table role="presentation" width="100%" cellpadding="0" cellspacing="0" class="rule" style="table-layout:fixed;margin:18px 0 20px;border-top:1px solid #e1e5ea;border-bottom:1px solid #e1e5ea;padding:7px 0">
<tr><td class="soft" style="width:35%;font-size:13px;line-height:19px;color:#5e6775;padding:7px 11px 7px 0;vertical-align:top">Reply to</td><td class="ink" style="font-size:14px;line-height:19px;color:#19202a;padding:7px 0;vertical-align:top;overflow-wrap:anywhere;word-break:break-word">${e(request.email)}</td></tr>
${detailsRow}
</table>
<p class="soft" style="margin:0;font-size:14px;line-height:1.5;color:#5e6775">The sender entered this email address; it has not been verified. Reply to this message to answer.</p>
<p class="soft rule" style="color:#5e6775;font-size:12px;line-height:1.4;border-top:1px solid #e1e5ea;margin:22px 0 0;padding-top:12px">Contact form &middot; Beacon Remote</p>
</td></tr></table><!--[if mso]></td></tr></table><![endif]--></td></tr></table></body></html>`;
}
