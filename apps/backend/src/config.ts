import { z } from "zod";

const schema = z.object({
  DATABASE_URL: z.string().url().startsWith("postgresql://"),
  WEB_ORIGIN: z.string().url(),
  HOST: z.string().default("127.0.0.1"),
  PORT: z.coerce.number().int().min(1).max(65535).default(3010),
  TRUST_PROXY_CIDR: z.string().min(1).optional(),
  // Public sign-up and email recovery need a mail provider (Resend) and are closed without one.
  RESEND_API_KEY: z.string().min(10).max(256).optional(),
  MAIL_FROM: z.string().min(5).max(200).optional(),
  PUBLIC_SIGNUP: z.literal("true").optional(),
  // Where the contact form's messages go. Without it, or without a mail provider, the form says it could not send.
  CONTACT_TO: z.email().max(254).optional(),
  // Google sign-in (ADR 0075): Remote's own OAuth client, never Beacon View's.
  GOOGLE_CLIENT_ID: z.string().min(10).max(256).optional(),
  GOOGLE_CLIENT_SECRET: z.string().min(10).max(256).optional(),
  // Saving to the person's own Google Drive (ADR 0099). On only once the same OAuth client has the Drive API, the
  // drive.file permission and the second redirect address.
  GOOGLE_DRIVE_ENABLED: z.literal("true").optional(),
  // Waking phones (ADR 0091): the Firebase sending account's key file, base64. Without it phones are only reached while
  // their app is awake.
  PUSH_KEY: z.string().min(100).max(8000).optional(),
  SIGNUPS_PER_DAY: z.coerce.number().int().min(1).max(10000).optional(),
  // Remote control is off until an operator turns it on; viewing needs only SESSION_SECRET.
  CONTROL_ENABLED: z.literal("true").optional(),
  // Authorization development only. No sign-in media is exposed by this flag.
  SIGNIN_AUTHORITY_ENABLED: z.literal("true").optional(),
  // Separate default-off switch for the integrated sign-in media journey.
  SIGNIN_MEDIA_ENABLED: z.literal("true").optional(),
  // ADR 0068, default off: a sign-in connection continues onto the owner's desktop when the owner signs in, instead
  // of handing over to a second connection. Needs sign-in media.
  CONSOLE_CONTINUITY_ENABLED: z.literal("true").optional(),
  // ADR 0097, default off until the sign-in worker has had its security review.
  PERSON_ADMINISTRATOR_ENABLED: z.literal("true").optional(),
  // Absolute cap on one session. Authority is re-proven every second, so this is a ceiling.
  SESSION_MAX_HOURS: z.coerce.number().int().min(1).max(24).optional(),
  // How long a session waits for its viewer to reconnect. Default: 120 s attended, 300 s trusted.
  RECONNECT_WINDOW_SECONDS: z.coerce.number().int().min(5).max(900).optional(),
  SESSION_SECRET: z
    .string()
    .regex(/^[a-f0-9]{64}$/)
    .optional(),
  // Signs the order that makes a removed computer uninstall itself (ADR 0081). The programs carry the public half, so
  // it cannot be replaced without new programs.
  REMOVAL_SIGNING_KEY: z
    .string()
    .regex(/^[a-f0-9]{64}$/)
    .optional(),
  STUN_URL: z
    .string()
    .regex(/^stun:[A-Za-z0-9.-]+:[0-9]+$/)
    .optional(),
  TURN_URLS: z
    .string()
    .transform((value) => value.split(",").map((url) => url.trim()))
    .pipe(
      z
        .array(
          z
            .string()
            .max(256)
            .refine((value) => {
              const match =
                /^(turn|turns):([A-Za-z0-9.-]+|\[[A-Fa-f0-9:]+\]):([0-9]{1,5})\?transport=(udp|tcp)$/.exec(
                  value,
                );
              return Boolean(
                match &&
                Number(match[3]) > 0 &&
                Number(match[3]) <= 65535 &&
                match[1] === "turn" &&
                match[4] === "udp",
              );
            }, "Use an explicit TURN host and port with UDP; native TCP/TLS TURN is unsupported"),
        )
        .min(1)
        .max(3),
    )
    .optional(),
  // Extra relay addresses for browsers only (review R35): TURN over TCP or TLS (for example turns:relay:443) so a
  // viewer on a network that blocks UDP can still connect. Computers keep the UDP list, which their WebRTC stack uses.
  TURN_BROWSER_URLS: z
    .string()
    .transform((value) => value.split(",").map((url) => url.trim()))
    .pipe(
      z
        .array(
          z
            .string()
            .max(256)
            .refine((value) => {
              const match =
                /^(turn|turns):([A-Za-z0-9.-]+|\[[A-Fa-f0-9:]+\]):([0-9]{1,5})\?transport=tcp$/.exec(
                  value,
                );
              return Boolean(
                match && Number(match[3]) > 0 && Number(match[3]) <= 65535,
              );
            }, "Use turn: or turns: with an explicit host, port and ?transport=tcp"),
        )
        .min(1)
        .max(3),
    )
    .optional(),
  TURN_SECRET: z.string().min(32).max(256).optional(),
  // What all relayed unattended pictures may use together, in bits per second (ADR 0079). Not set: 64 Mbit/s, half of
  // what the relay itself is limited to, because support sessions, files and sound pass through it too.
  RELAY_PICTURE_BPS: z.coerce
    .number()
    .int()
    .min(1_000_000)
    .max(1_000_000_000)
    .optional(),
  ICE_TRANSPORT_POLICY: z.enum(["all", "relay"]).optional(),
  NODE_ENV: z
    .enum(["development", "test", "production"])
    .default("development"),
});
export type Config = z.infer<typeof schema>;
export function parseConfig(env: NodeJS.ProcessEnv): Config {
  // An empty value means "not set": Compose passes optional settings through as empty strings.
  const set = Object.fromEntries(
    Object.entries(env).filter(([, value]) => value !== ""),
  );
  const config = schema.parse(set);
  if (config.NODE_ENV === "production" && !config.REMOVAL_SIGNING_KEY) {
    throw new Error(
      "REMOVAL_SIGNING_KEY is required: removed computers obey only a signed order",
    );
  }
  if (config.CONTROL_ENABLED && !config.SESSION_SECRET) {
    throw new Error("Remote control requires enabled view sessions");
  }
  if (config.SIGNIN_MEDIA_ENABLED && !config.SIGNIN_AUTHORITY_ENABLED) {
    throw new Error("Sign-in media requires separate sign-in authority");
  }
  if (config.CONSOLE_CONTINUITY_ENABLED && !config.SIGNIN_MEDIA_ENABLED) {
    throw new Error("Console continuity requires sign-in media");
  }
  if (config.PERSON_ADMINISTRATOR_ENABLED && !config.SIGNIN_MEDIA_ENABLED) {
    throw new Error("Administrator prompts for people need sign-in media");
  }
  if (
    config.SIGNIN_AUTHORITY_ENABLED &&
    (!config.CONTROL_ENABLED || !config.SESSION_SECRET)
  ) {
    throw new Error(
      "Sign-in authority requires enabled owner control and sessions",
    );
  }
  if (config.TURN_BROWSER_URLS && !config.TURN_URLS) {
    throw new Error("TURN_BROWSER_URLS needs TURN_URLS and TURN_SECRET");
  }
  if (Boolean(config.TURN_URLS) !== Boolean(config.TURN_SECRET)) {
    throw new Error("TURN_URLS and TURN_SECRET must be configured together");
  }
  if (config.TURN_URLS && !config.SESSION_SECRET) {
    throw new Error("TURN requires enabled view sessions");
  }
  if (config.ICE_TRANSPORT_POLICY === "relay" && !config.TURN_URLS) {
    throw new Error("Relay-only policy requires TURN configuration");
  }
  // Without SESSION_SECRET, two-step sign-in secrets cannot be unsealed. Production must fail at
  // startup rather than silently signing MFA-enabled accounts in with one factor.
  if (config.NODE_ENV === "production" && !config.SESSION_SECRET) {
    throw new Error(
      "SESSION_SECRET is required in production: two-step sign-in fails closed without it",
    );
  }
  if (Boolean(config.RESEND_API_KEY) !== Boolean(config.MAIL_FROM)) {
    throw new Error("RESEND_API_KEY and MAIL_FROM must be configured together");
  }
  if (Boolean(config.GOOGLE_CLIENT_ID) !== Boolean(config.GOOGLE_CLIENT_SECRET))
    throw new Error(
      "GOOGLE_CLIENT_ID and GOOGLE_CLIENT_SECRET must be configured together",
    );
  if (config.PUBLIC_SIGNUP && !config.RESEND_API_KEY) {
    throw new Error("PUBLIC_SIGNUP requires a configured mail provider");
  }
  const origin = new URL(config.WEB_ORIGIN);
  if (
    origin.origin !== config.WEB_ORIGIN ||
    (config.NODE_ENV === "production" && origin.protocol !== "https:")
  ) {
    throw new Error(
      "WEB_ORIGIN must be a bare origin; production requires HTTPS",
    );
  }
  return config;
}
