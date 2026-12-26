//! The `beacon-clipboard-v1` data channel (ADR 0060). Each message is one JSON command and each answer one JSON reply.
//! What may move is set by the person at this computer (`clipboard::Mode`); writing the clipboard also needs their
//! approval for this connection (the clipboard bit in the shared permission flags), which Automatic mode counts as.
//! Contents are never logged. In Automatic mode a change made at this computer is pushed to the viewer unless the
//! program that made it marked it as protected.

use crate::channel::Channel;
use crate::clipboard::{ClipboardText, Mode, MAX_HTML_BYTES, MAX_WRITE_CHARS};
use crate::files_transport::CLIPBOARD_BIT;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use webrtc::data_channel::DataChannelEvent;

/// Largest message accepted: 8,000 characters is at most 32,000 bytes of UTF-8, plus formatted text
/// (`MAX_HTML_BYTES`) and the envelope.
pub const MAX_MESSAGE: usize = 64 * 1024;
/// Formatted text goes with a reply only while the whole reply stays under this (the text always goes).
const MAX_REPLY_CONTENT: usize = 56 * 1024;

/// The clipboard as a reply or push: the text, and its formatted version when both fit in one message.
fn clipboard_reply(clip: &ClipboardText, auto: bool) -> Value {
    let mut reply = json!({"type": "clipboard", "text": clip.text, "truncated": clip.truncated});
    if let Some(html) = clip.html.as_deref() {
        if html.len() <= MAX_HTML_BYTES && clip.text.len() + html.len() <= MAX_REPLY_CONTENT {
            reply["html"] = json!(html);
        }
    }
    if auto {
        reply["auto"] = json!(true);
    }
    reply
}

/// One write or read a second and thirty a minute; more is refused, and the channel stays open.
pub struct Limiter {
    last: Option<Instant>,
    window: Instant,
    count: u32,
}

impl Limiter {
    pub fn new(now: Instant) -> Self {
        Self {
            last: None,
            window: now,
            count: 0,
        }
    }

    pub fn allow(&mut self, now: Instant) -> bool {
        if now.duration_since(self.window) >= Duration::from_secs(60) {
            self.window = now;
            self.count = 0;
        }
        if self.count >= 30
            || self
                .last
                .is_some_and(|at| now.duration_since(at) < Duration::from_secs(1))
        {
            return false;
        }
        self.last = Some(now);
        self.count += 1;
        true
    }
}

fn refused(reason: &str) -> Value {
    json!({"type": "refused", "reason": reason})
}

/// Whether writing is approved: Automatic counts as approval, otherwise the connection's clipboard bit does.
pub fn approved(mode: Mode, flags: &AtomicU8) -> bool {
    mode == Mode::Auto || flags.load(Ordering::Acquire) & CLIPBOARD_BIT != 0
}

/// What is true when a message arrives.
#[derive(Clone, Copy)]
pub struct Context<'a> {
    pub mode: Mode,
    pub flags: &'a AtomicU8,
    pub paused: bool,
    /// Whether this connection has control: the clipboard, like the keyboard, is for a controller.
    pub control: bool,
    pub now: Instant,
}

/// Answers one message. The mode and permission are checked before the contents are looked at, and the contents
/// never leave this function except into the callbacks.
pub fn answer(
    message: &[u8],
    context: &Context,
    limiter: &mut Limiter,
    write: impl FnOnce(&str, Option<&str>) -> bool,
    read: impl FnOnce() -> Option<ClipboardText>,
) -> Value {
    let Context {
        mode,
        flags,
        paused,
        control,
        now,
    } = *context;
    let Ok(value) = serde_json::from_slice::<Value>(message) else {
        return refused("invalid");
    };
    let Some(op) = value.get("op").and_then(Value::as_str) else {
        return refused("invalid");
    };
    // A viewer may always ask what the setting is, so it can show the right state.
    if op == "hello" {
        return json!({"type": "mode", "mode": mode.as_str(), "approved": approved(mode, flags), "images": true, "files": true});
    }
    if mode == Mode::Off {
        return refused("off");
    }
    if paused {
        return refused("paused");
    }
    if !control {
        return refused("needs-control");
    }
    match op {
        "write" => {
            let Some(text) = value.get("text").and_then(Value::as_str) else {
                return refused("invalid");
            };
            if text.chars().count() > MAX_WRITE_CHARS {
                return refused("too-long");
            }
            if !approved(mode, flags) {
                return refused("needs-approval");
            }
            if !limiter.allow(now) {
                return refused("too-fast");
            }
            // Formatted text is optional: one that is too large or not a string is left out, the text still goes.
            let html = value
                .get("html")
                .and_then(Value::as_str)
                .filter(|html| !html.is_empty() && html.len() <= MAX_HTML_BYTES);
            if write(text, html) {
                json!({"type": "written", "chars": text.chars().count()})
            } else {
                refused("unavailable")
            }
        }
        // Roadmap M2: the files the viewer just sent (pasted there) go on the clipboard, ready to paste in Explorer.
        // Only files this computer received in the last two minutes can be named, by how many, never by path.
        "write-files" => {
            let count = value.get("count").and_then(Value::as_u64).unwrap_or(0) as usize;
            if count == 0 || count > 64 {
                return refused("invalid");
            }
            if !approved(mode, flags) {
                return refused("needs-approval");
            }
            if !limiter.allow(now) {
                return refused("too-fast");
            }
            let paths = crate::files::recently_received(count);
            if paths.is_empty() {
                return refused("unavailable");
            }
            if crate::clipboard_image::write_files(&paths) {
                json!({"type": "written-files", "count": paths.len()})
            } else {
                refused("unavailable")
            }
        }
        "read" => {
            if !limiter.allow(now) {
                return refused("too-fast");
            }
            match read() {
                Some(clip) => clipboard_reply(&clip, false),
                None => {
                    json!({"type": "clipboard", "text": "", "truncated": false, "unavailable": true})
                }
            }
        }
        _ => refused("invalid"),
    }
}

/// Base64 characters of image per message (well under `MAX_MESSAGE` with the envelope).
pub const IMAGE_PART: usize = 48_000;

/// An image a viewer is sending, piece by piece.
pub struct IncomingImage {
    size: usize,
    data: Vec<u8>,
}

/// Answers a viewer's image message (`write-image` starts one with its size, `image-part` continues it; `more`
/// false ends it). The mode, control and approval are checked on the first piece; the declared size is enforced on
/// every piece. Returns a reply only for the last piece or the first refusal; pieces in between, and pieces after a
/// refusal, are not answered.
pub fn image_message(
    value: &Value,
    context: &Context,
    incoming: &mut Option<IncomingImage>,
    limiter: &mut Limiter,
    write: impl FnOnce(&[u8]) -> bool,
) -> Option<Value> {
    use base64::Engine;
    let op = value.get("op").and_then(Value::as_str)?;
    let refuse = |incoming: &mut Option<IncomingImage>, reason: &str| {
        *incoming = None;
        Some(refused(reason))
    };
    // A piece of an image that was refused or never started is ignored: the viewer has had its one answer.
    if op == "image-part" && incoming.is_none() {
        return None;
    }
    if op != "write-image" && op != "image-part" {
        return refuse(incoming, "invalid");
    }
    if context.mode == Mode::Off {
        return refuse(incoming, "off");
    }
    if context.paused {
        return refuse(incoming, "paused");
    }
    if !context.control {
        return refuse(incoming, "needs-control");
    }
    // On every piece, so that taking the permission away also stops an image that is on its way.
    if !approved(context.mode, context.flags) {
        return refuse(incoming, "needs-approval");
    }
    if op == "write-image" {
        let size = value.get("size").and_then(Value::as_u64).unwrap_or(0) as usize;
        if size == 0 || size > crate::clipboard_image::MAX_IMAGE_BYTES {
            return refuse(incoming, "too-long");
        }
        if !limiter.allow(context.now) {
            return refuse(incoming, "too-fast");
        }
        *incoming = Some(IncomingImage {
            size,
            data: Vec::with_capacity(size),
        });
    }
    let Some(part) = value
        .get("data")
        .and_then(Value::as_str)
        .filter(|part| part.len() <= IMAGE_PART)
        .and_then(|part| base64::engine::general_purpose::STANDARD.decode(part).ok())
    else {
        return refuse(incoming, "invalid");
    };
    let image = incoming.as_mut()?;
    if image.data.len() + part.len() > image.size {
        return refuse(incoming, "invalid");
    }
    image.data.extend_from_slice(&part);
    if value.get("more").and_then(Value::as_bool) == Some(true) {
        return None;
    }
    let image = incoming.take()?;
    if image.data.len() != image.size {
        return Some(refused("invalid"));
    }
    Some(if write(&image.data) {
        json!({"type": "written-image", "bytes": image.size})
    } else {
        refused("unavailable")
    })
}

/// A PNG as the messages that carry it: a clipboard message announcing it, then its pieces.
pub fn image_messages(png: &[u8], auto: bool) -> Vec<Value> {
    use base64::Engine;
    let encoded = base64::engine::general_purpose::STANDARD.encode(png);
    let mut header = json!({"type": "clipboard", "text": "", "truncated": false, "image": {"mime": "image/png", "size": png.len()}});
    if auto {
        header["auto"] = json!(true);
    }
    let mut out = vec![header];
    let pieces = encoded.len().div_ceil(IMAGE_PART).max(1);
    for index in 0..pieces {
        let start = index * IMAGE_PART;
        let end = (start + IMAGE_PART).min(encoded.len());
        out.push(
            json!({"type": "image-part", "data": &encoded[start..end], "more": index + 1 < pieces}),
        );
    }
    out
}

pub fn start(
    channel: Arc<dyn Channel>,
    authority: crate::input_transport::Authority,
    flags: Arc<AtomicU8>,
    control: Arc<AtomicBool>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let result = run(channel.clone(), &authority, &flags, &control).await;
        let _ = tokio::time::timeout(Duration::from_millis(500), channel.close()).await;
        if result.is_err() {
            println!("Clipboard channel stopped: invalid message or expired authority.");
        }
    })
}

async fn send(channel: &Arc<dyn Channel>, reply: &Value) -> Result<(), ()> {
    tokio::time::timeout(
        Duration::from_millis(500),
        channel.send_text(&reply.to_string()),
    )
    .await
    .map_err(|_| ())?
    .map_err(|_| ())
}

/// Sends an image piece by piece while `allowed` says so. When it no longer does, the rest is not sent: an empty last
/// piece ends it, and the viewer drops an image that is shorter than announced.
async fn send_image(
    channel: &Arc<dyn Channel>,
    png: &[u8],
    auto: bool,
    allowed: impl Fn() -> bool,
) -> Result<(), ()> {
    for (at, message) in image_messages(png, auto).iter().enumerate() {
        if !allowed() {
            if at > 0 {
                send(
                    channel,
                    &json!({"type": "image-part", "data": "", "more": false}),
                )
                .await?;
            }
            break;
        }
        send(channel, message).await?;
    }
    Ok(())
}

async fn run(
    channel: Arc<dyn Channel>,
    authority: &crate::input_transport::Authority,
    flags: &AtomicU8,
    control: &AtomicBool,
) -> Result<(), ()> {
    let mut tick = tokio::time::interval(Duration::from_millis(250));
    // The channel is created before the connection is up, so authority is only judged once it has opened;
    // a channel that never opens is given up on after a minute.
    let mut opened = false;
    let started = Instant::now();
    let mut limiter = Limiter::new(started);
    let mut announced: Option<Mode> = None;
    let mut seen = crate::clipboard::sequence();
    let mut own = None::<u32>;
    // The viewer said it understands images (an older one would take image pieces for replies).
    let mut viewer_images = false;
    let mut incoming = None::<IncomingImage>;
    loop {
        tokio::select! {
            _ = tick.tick() => {
                if (opened && authority.ended()) || (!opened && started.elapsed() > Duration::from_secs(60)) {
                    return Ok(());
                }
                // Locked: the clipboard is left alone; a copy made meanwhile is noticed once the desktop is back.
                if !opened || !authority.live() {
                    continue;
                }
                let mode = crate::clipboard::mode();
                // A change of the setting is told to the viewer at once, so its buttons follow.
                if announced != Some(mode) {
                    announced = Some(mode);
                    send(&channel, &json!({"type": "mode", "mode": mode.as_str(), "approved": approved(mode, flags), "images": true, "files": true})).await?;
                }
                // Automatic: a copy made here goes to the viewer, unless it is ours or marked protected.
                let now_seq = crate::clipboard::sequence();
                if now_seq != seen {
                    seen = now_seq;
                    if mode == Mode::Auto && !crate::pause::is_paused() && own != Some(now_seq) && !crate::clipboard::protected() {
                        match crate::clipboard::read_text() {
                            Some(clip) if !clip.text.is_empty() => send(&channel, &clipboard_reply(&clip, true)).await?,
                            // No text: an image, if the viewer can take one.
                            _ if viewer_images => {
                                if let Some(png) = crate::clipboard_image::read_png() {
                                    send_image(&channel, &png, true, || {
                                        crate::clipboard::mode() == Mode::Auto && !crate::pause::is_paused() && authority.live()
                                    }).await?;
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }
            event = channel.poll() => match event {
                Some(DataChannelEvent::OnMessage(message)) => {
                    if authority.ended() {
                        return Ok(());
                    }
                    if !message.is_string || message.data.len() > MAX_MESSAGE {
                        return Err(());
                    }
                    let mode = crate::clipboard::mode();
                    let parsed = serde_json::from_slice::<Value>(&message.data[..]).ok();
                    let op = parsed.as_ref().and_then(|value| value.get("op")).and_then(Value::as_str).unwrap_or("");
                    if op == "hello" && parsed.as_ref().and_then(|value| value.get("images")).and_then(Value::as_bool) == Some(true) {
                        viewer_images = true;
                    }
                    if op == "write-image" || op == "image-part" {
                        let mut wrote_image = false;
                        let reply = image_message(
                            parsed.as_ref().unwrap_or(&Value::Null),
                            &Context {
                                mode,
                                flags,
                                paused: crate::pause::is_paused() || !authority.live(),
                                // Someone watching must not replace what the driver copied.
                                control: control.load(Ordering::Acquire) && crate::driver::is_driving(),
                                now: Instant::now(),
                            },
                            &mut incoming,
                            &mut limiter,
                            |png| {
                                wrote_image = crate::clipboard_image::write_png(png);
                                wrote_image
                            },
                        );
                        if wrote_image {
                            own = Some(crate::clipboard::sequence());
                            seen = crate::clipboard::sequence();
                            crate::clipboard::note_write();
                            println!("A viewer set an image on the clipboard.");
                        }
                        if let Some(reply) = reply {
                            send(&channel, &reply).await?;
                        }
                        continue;
                    }
                    let mut wrote = false;
                    let reply = answer(
                        &message.data[..],
                        &Context {
                            mode,
                            flags,
                            paused: crate::pause::is_paused() || !authority.live(),
                            // Someone watching must not replace what the driver copied.
                                control: control.load(Ordering::Acquire) && crate::driver::is_driving(),
                            now: Instant::now(),
                        },
                        &mut limiter,
                        |text, html| {
                            let ok = crate::clipboard::write_text_html(text, html);
                            wrote = ok;
                            ok
                        },
                        crate::clipboard::read_text,
                    );
                    if wrote {
                        // Our own write must not bounce straight back to the viewer in Automatic mode.
                        own = Some(crate::clipboard::sequence());
                        seen = crate::clipboard::sequence();
                        crate::clipboard::note_write();
                        println!("A viewer set the clipboard.");
                    }
                    // A read with no text on the clipboard: its image instead, when the viewer can take one.
                    let no_text = reply.get("type").and_then(Value::as_str) == Some("clipboard")
                        && reply.get("text").and_then(Value::as_str).is_some_and(str::is_empty);
                    if op == "read" && no_text && viewer_images && authority.live() {
                        if let Some(png) = crate::clipboard_image::read_png() {
                            send_image(&channel, &png, false, || {
                                crate::clipboard::mode() != Mode::Off
                                    && !crate::pause::is_paused()
                                    && authority.live()
                                    && control.load(Ordering::Acquire)
                            }).await?;
                            continue;
                        }
                    }
                    send(&channel, &reply).await?;
                }
                Some(DataChannelEvent::OnClose | DataChannelEvent::OnError) | None => return Ok(()),
                Some(DataChannelEvent::OnOpen) => opened = true,
                Some(_) => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(
        message: &str,
        mode: Mode,
        bits: u8,
        paused: bool,
        limiter: &mut Limiter,
        now: Instant,
    ) -> (Value, Option<String>) {
        let flags = AtomicU8::new(bits);
        let mut written = None;
        let mut written_html = None::<String>;
        let reply = answer(
            message.as_bytes(),
            &Context {
                mode,
                flags: &flags,
                paused,
                control: true,
                now,
            },
            limiter,
            |text, html| {
                written = Some(text.to_string());
                written_html = html.map(str::to_string);
                true
            },
            || {
                Some(ClipboardText {
                    text: "from the computer".into(),
                    truncated: false,
                    html: Some("<b>from</b> the computer".into()),
                })
            },
        );
        (reply, written)
    }

    #[test]
    fn an_image_arrives_in_pieces_and_is_written_once_whole() {
        use base64::Engine;
        let now = Instant::now();
        let mut limiter = Limiter::new(now);
        let flags = AtomicU8::new(CLIPBOARD_BIT);
        let context = Context {
            mode: Mode::Button,
            flags: &flags,
            paused: false,
            control: true,
            now,
        };
        let png = vec![7u8; 100];
        let encoded = base64::engine::general_purpose::STANDARD.encode(&png);
        let mut incoming = None;
        let first = json!({"op": "write-image", "size": 100, "data": &encoded[..60], "more": true});
        assert_eq!(
            image_message(&first, &context, &mut incoming, &mut limiter, |_| panic!(
                "not yet"
            )),
            None
        );
        let mut written = Vec::new();
        let last = json!({"op": "image-part", "data": &encoded[60..], "more": false});
        let reply = image_message(&last, &context, &mut incoming, &mut limiter, |bytes| {
            written = bytes.to_vec();
            true
        });
        assert_eq!(reply, Some(json!({"type": "written-image", "bytes": 100})));
        assert_eq!(written, png);
        assert!(incoming.is_none());
    }

    #[test]
    fn taking_the_permission_away_stops_an_image_on_its_way() {
        use base64::Engine;
        let now = Instant::now();
        let mut limiter = Limiter::new(now);
        let flags = AtomicU8::new(CLIPBOARD_BIT);
        let context = Context {
            mode: Mode::Button,
            flags: &flags,
            paused: false,
            control: true,
            now,
        };
        let data = base64::engine::general_purpose::STANDARD.encode([1u8; 30]);
        let mut incoming = None;
        let first = json!({"op": "write-image", "size": 60, "data": data, "more": true});
        let last = json!({"op": "image-part", "data": data, "more": false});
        let mut give = |message: &Value| {
            image_message(message, &context, &mut incoming, &mut limiter, |_| {
                panic!("must not write")
            })
        };
        assert_eq!(give(&first), None);
        flags.store(0, Ordering::Release);
        assert_eq!(give(&last), Some(refused("needs-approval")));
        // Granting it again does not bring the stopped image back.
        flags.store(CLIPBOARD_BIT, Ordering::Release);
        assert_eq!(give(&last), None);
    }

    #[test]
    fn images_follow_the_mode_approval_and_declared_size() {
        use base64::Engine;
        let now = Instant::now();
        let flags = AtomicU8::new(0);
        let data = base64::engine::general_purpose::STANDARD.encode([1u8; 10]);
        let start = json!({"op": "write-image", "size": 10, "data": data, "more": false});
        let try_with = |mode, control| {
            let mut limiter = Limiter::new(now);
            let context = Context {
                mode,
                flags: &flags,
                paused: false,
                control,
                now,
            };
            image_message(&start, &context, &mut None, &mut limiter, |_| {
                panic!("must not write")
            })
        };
        assert_eq!(try_with(Mode::Off, true), Some(refused("off")));
        assert_eq!(
            try_with(Mode::Button, false),
            Some(refused("needs-control"))
        );
        assert_eq!(
            try_with(Mode::Button, true),
            Some(refused("needs-approval"))
        );
        // Larger than declared, a piece with nothing started, and an oversize declaration are refused.
        let approved_flags = AtomicU8::new(CLIPBOARD_BIT);
        let context = Context {
            mode: Mode::Button,
            flags: &approved_flags,
            paused: false,
            control: true,
            now,
        };
        let mut limiter = Limiter::new(now);
        let mut incoming = None;
        let liar = json!({"op": "write-image", "size": 5, "data": data, "more": false});
        assert_eq!(
            image_message(&liar, &context, &mut incoming, &mut limiter, |_| panic!()),
            Some(refused("invalid"))
        );
        let stray = json!({"op": "image-part", "data": data, "more": false});
        assert_eq!(
            image_message(&stray, &context, &mut incoming, &mut limiter, |_| panic!()),
            None
        );
        let huge = json!({"op": "write-image", "size": crate::clipboard_image::MAX_IMAGE_BYTES + 1, "data": "", "more": false});
        assert_eq!(
            image_message(&huge, &context, &mut incoming, &mut limiter, |_| panic!()),
            Some(refused("too-long"))
        );
    }

    #[test]
    fn an_image_is_sent_as_a_header_and_pieces_that_rebuild_it() {
        use base64::Engine;
        let png: Vec<u8> = (0..(IMAGE_PART * 2)).map(|i| i as u8).collect();
        let messages = image_messages(&png, true);
        assert_eq!(messages[0]["image"]["size"], png.len());
        assert_eq!(messages[0]["auto"], true);
        let joined: String = messages[1..]
            .iter()
            .map(|m| m["data"].as_str().unwrap())
            .collect();
        assert_eq!(
            base64::engine::general_purpose::STANDARD
                .decode(joined)
                .unwrap(),
            png
        );
        assert_eq!(messages.last().unwrap()["more"], false);
        assert!(messages[1..messages.len() - 1]
            .iter()
            .all(|m| m["more"] == true));
        assert!(messages.iter().all(|m| m.to_string().len() < MAX_MESSAGE));
    }

    #[test]
    fn formatted_text_goes_with_the_text_both_ways_and_is_dropped_when_too_large() {
        let now = Instant::now();
        let mut limiter = Limiter::new(now);
        let (reply, _) = ask(
            r#"{"op":"read"}"#,
            Mode::Button,
            CLIPBOARD_BIT,
            false,
            &mut limiter,
            now,
        );
        assert_eq!(reply["html"], "<b>from</b> the computer");
        // A write carries its formatting to the clipboard; an oversize one is left out and the text still goes.
        let flags = AtomicU8::new(CLIPBOARD_BIT);
        let context = |at| Context {
            mode: Mode::Button,
            flags: &flags,
            paused: false,
            control: true,
            now: at,
        };
        let mut seen = None;
        answer(
            br#"{"op":"write","text":"hi","html":"<i>hi</i>"}"#,
            &context(now + Duration::from_secs(2)),
            &mut limiter,
            |_, html| {
                seen = html.map(str::to_string);
                true
            },
            || None,
        );
        assert_eq!(seen.as_deref(), Some("<i>hi</i>"));
        let big = format!(
            r#"{{"op":"write","text":"hi","html":"{}"}}"#,
            "x".repeat(MAX_HTML_BYTES + 1)
        );
        let mut wrote_text = false;
        answer(
            big.as_bytes(),
            &context(now + Duration::from_secs(4)),
            &mut limiter,
            |text, html| {
                wrote_text = text == "hi" && html.is_none();
                true
            },
            || None,
        );
        assert!(wrote_text);
        // A reply that would be too large keeps the text and leaves the formatting out.
        let long = ClipboardText {
            text: "y".repeat(40 * 1024),
            truncated: false,
            html: Some("z".repeat(20 * 1024)),
        };
        assert!(clipboard_reply(&long, true).get("html").is_none());
    }

    #[test]
    fn off_refuses_everything_but_telling_the_viewer_it_is_off() {
        let now = Instant::now();
        let mut limiter = Limiter::new(now);
        for message in [r#"{"op":"write","text":"x"}"#, r#"{"op":"read"}"#] {
            let (reply, written) = ask(message, Mode::Off, CLIPBOARD_BIT, false, &mut limiter, now);
            assert_eq!(reply, refused("off"));
            assert!(written.is_none());
        }
        let (reply, _) = ask(r#"{"op":"hello"}"#, Mode::Off, 0, false, &mut limiter, now);
        assert_eq!(
            reply,
            json!({"type": "mode", "mode": "off", "approved": false, "images": true, "files": true})
        );
    }

    #[test]
    fn button_mode_writes_only_after_the_connection_is_approved() {
        let now = Instant::now();
        let mut limiter = Limiter::new(now);
        let (reply, written) = ask(
            r#"{"op":"write","text":"hello"}"#,
            Mode::Button,
            0,
            false,
            &mut limiter,
            now,
        );
        assert_eq!(reply, refused("needs-approval"));
        assert!(written.is_none());
        let (reply, written) = ask(
            r#"{"op":"write","text":"hello"}"#,
            Mode::Button,
            CLIPBOARD_BIT,
            false,
            &mut limiter,
            now,
        );
        assert_eq!(reply, json!({"type": "written", "chars": 5}));
        assert_eq!(written.as_deref(), Some("hello"));
    }

    #[test]
    fn automatic_mode_counts_as_the_approval() {
        let now = Instant::now();
        let mut limiter = Limiter::new(now);
        let (reply, written) = ask(
            r#"{"op":"write","text":"hi"}"#,
            Mode::Auto,
            0,
            false,
            &mut limiter,
            now,
        );
        assert_eq!(reply, json!({"type": "written", "chars": 2}));
        assert_eq!(written.as_deref(), Some("hi"));
    }

    #[test]
    fn a_view_only_connection_has_no_clipboard() {
        let now = Instant::now();
        let mut limiter = Limiter::new(now);
        let flags = AtomicU8::new(CLIPBOARD_BIT);
        for message in [r#"{"op":"write","text":"x"}"#, r#"{"op":"read"}"#] {
            let reply = answer(
                message.as_bytes(),
                &Context {
                    mode: Mode::Auto,
                    flags: &flags,
                    paused: false,
                    control: false,
                    now,
                },
                &mut limiter,
                |_, _| panic!("must not write"),
                || panic!("must not read"),
            );
            assert_eq!(reply, refused("needs-control"));
        }
    }

    #[test]
    fn a_paused_share_moves_nothing() {
        let now = Instant::now();
        let mut limiter = Limiter::new(now);
        let (reply, written) = ask(
            r#"{"op":"write","text":"hi"}"#,
            Mode::Auto,
            CLIPBOARD_BIT,
            true,
            &mut limiter,
            now,
        );
        assert_eq!(reply, refused("paused"));
        assert!(written.is_none());
        let (reply, _) = ask(r#"{"op":"read"}"#, Mode::Button, 0, true, &mut limiter, now);
        assert_eq!(reply, refused("paused"));
    }

    #[test]
    fn reading_follows_the_mode_and_needs_no_separate_approval() {
        let now = Instant::now();
        let mut limiter = Limiter::new(now);
        let (reply, _) = ask(
            r#"{"op":"read"}"#,
            Mode::Button,
            0,
            false,
            &mut limiter,
            now,
        );
        assert_eq!(
            reply,
            json!({"type": "clipboard", "text": "from the computer", "truncated": false, "html": "<b>from</b> the computer"})
        );
    }

    #[test]
    fn long_malformed_and_unknown_messages_are_refused_without_writing() {
        let now = Instant::now();
        let mut limiter = Limiter::new(now);
        let long = format!(
            r#"{{"op":"write","text":"{}"}}"#,
            "a".repeat(MAX_WRITE_CHARS + 1)
        );
        let exact = format!(
            r#"{{"op":"write","text":"{}"}}"#,
            "a".repeat(MAX_WRITE_CHARS)
        );
        let (reply, written) = ask(&long, Mode::Auto, 0, false, &mut limiter, now);
        assert_eq!(reply, refused("too-long"));
        assert!(written.is_none());
        let (reply, _) = ask(&exact, Mode::Auto, 0, false, &mut limiter, now);
        assert_eq!(reply["type"], "written");
        for bad in [
            "not json",
            r#"{"op":5}"#,
            r#"{"op":"write"}"#,
            r#"{"op":"delete"}"#,
            r#"{}"#,
        ] {
            let (reply, written) = ask(
                bad,
                Mode::Auto,
                CLIPBOARD_BIT,
                false,
                &mut limiter,
                now + Duration::from_secs(5),
            );
            assert_eq!(reply, refused("invalid"), "{bad}");
            assert!(written.is_none());
        }
    }

    #[test]
    fn writes_are_limited_to_one_a_second_and_thirty_a_minute() {
        let start = Instant::now();
        let mut limiter = Limiter::new(start);
        assert!(limiter.allow(start));
        assert!(!limiter.allow(start + Duration::from_millis(500)));
        assert!(limiter.allow(start + Duration::from_millis(1100)));
        let mut limiter = Limiter::new(start);
        let mut allowed = 0;
        // One try every 1.1 seconds for 59 seconds: only thirty are let through.
        for step in 0..54 {
            if limiter.allow(start + Duration::from_millis(step * 1100)) {
                allowed += 1;
            }
        }
        assert_eq!(allowed, 30);
        // A new minute starts fresh.
        assert!(limiter.allow(start + Duration::from_secs(130)));
    }

    #[test]
    fn a_refused_write_reports_too_fast_without_touching_the_clipboard() {
        let now = Instant::now();
        let mut limiter = Limiter::new(now);
        let (first, written) = ask(
            r#"{"op":"write","text":"a"}"#,
            Mode::Auto,
            0,
            false,
            &mut limiter,
            now,
        );
        assert_eq!(first["type"], "written");
        assert!(written.is_some());
        let (second, written) = ask(
            r#"{"op":"write","text":"b"}"#,
            Mode::Auto,
            0,
            false,
            &mut limiter,
            now + Duration::from_millis(100),
        );
        assert_eq!(second, refused("too-fast"));
        assert!(written.is_none());
    }
}
