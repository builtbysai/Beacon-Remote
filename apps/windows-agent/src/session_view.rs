//! The one place a connection request and a running session are shown (ADR 0059). It is a page inside the host
//! window, driven entirely by what the capture helper reports through `session_hub`. It only ever sends answers and
//! commands; the helper decides whether they still apply.
//!
//! Decline is the default (focused, and the only default button). Stop is always on screen while sharing and is
//! never behind another click.
#![allow(clippy::missing_safety_doc)]
use crate::{
    native_ui as ui,
    session_hub::{self, View},
};
use beacon_remote_session::ui_protocol::{PromptKind, ToHelper};
use std::{
    io,
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::{
        BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateSolidBrush, DeleteDC,
        DeleteObject, EndPaint, FillRect, InvalidateRect, RedrawWindow, SelectObject, PAINTSTRUCT,
        RDW_ALLCHILDREN, RDW_INVALIDATE, SRCCOPY,
    },
    System::LibraryLoader::GetModuleHandleW,
    UI::{
        Controls::{DRAWITEMSTRUCT, ODS_DISABLED, ODS_FOCUS, ODS_SELECTED},
        Input::KeyboardAndMouse::{GetFocus, SetFocus},
        WindowsAndMessaging::*,
    },
};

pub const BACK_HEIGHT_REQUEST: i32 = 464;
pub const BACK_HEIGHT_SHARING: i32 = 392;
pub const BACK_HEIGHT_MORE: i32 = 524;
const CLASS: &str = "BeaconRemoteSessionPage";

/// The dialog keyboard's Escape.
const IDCANCEL_ID: i32 = 2;
const DECLINE: i32 = 401;
const ALLOW: i32 = 402;
const STOP: i32 = 403;
const PAUSE: i32 = 404;
const MUTE: i32 = 405;
const SEND: i32 = 406;
const REVOKE: i32 = 407;
const CK_FILES: i32 = 411;
const CK_RECORD: i32 = 412;
const CK_AUDIO: i32 = 413;
const CARD_VIEW: i32 = 421;
const CARD_CONTROL: i32 = 422;
const ALL: [i32; 12] = [
    DECLINE,
    ALLOW,
    STOP,
    PAUSE,
    MUTE,
    SEND,
    REVOKE,
    CK_FILES,
    CK_RECORD,
    CK_AUDIO,
    CARD_VIEW,
    CARD_CONTROL,
];

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(Some(0)).collect()
}

struct Page {
    palette: ui::Palette,
    clocks: [Option<String>; 2],
    scale: f32,
    view: View,
    // What the person has ticked on the first request.
    control: bool,
    files: bool,
    recording: bool,
    audio: bool,
    prompt_id: u32,
}

/// Everyone connected, the one with the mouse and keyboard first and marked when there are several.
fn who(people: &[beacon_remote_session::ui_protocol::SessionState], only: &str) -> String {
    if people.len() < 2 {
        return only.to_owned();
    }
    let mut names: Vec<_> = people.iter().collect();
    names.sort_by_key(|person| !person.driving);
    let names: Vec<_> = names
        .iter()
        .map(|person| {
            if person.driving {
                format!("{} (in control)", person.controller)
            } else {
                person.controller.clone()
            }
        })
        .collect();
    format!("{} people: {}", people.len(), names.join(", "))
}

/// The window height the current view needs, in device-independent pixels.
pub fn height(view: &View) -> i32 {
    match &view.prompt {
        Some((prompt, _)) if prompt.kind == PromptKind::First => BACK_HEIGHT_REQUEST,
        Some(_) => BACK_HEIGHT_MORE,
        None => BACK_HEIGHT_SHARING,
    }
}

/// Creates the page over `client` (the host window's client area).
pub unsafe fn embed(parent: HWND, client: RECT, scale: f32) -> Result<HWND, io::Error> {
    let instance = GetModuleHandleW(null());
    let class = wide(CLASS);
    let description = WNDCLASSW {
        lpfnWndProc: Some(procedure),
        hInstance: instance,
        lpszClassName: class.as_ptr(),
        hCursor: LoadCursorW(null_mut(), IDC_ARROW),
        ..std::mem::zeroed()
    };
    RegisterClassW(&description);
    let page = Box::into_raw(Box::new(Page {
        palette: ui::palette(),
        clocks: Default::default(),
        scale,
        view: session_hub::view(),
        control: false,
        files: false,
        recording: false,
        audio: false,
        prompt_id: 0,
    }));
    let window = CreateWindowExW(
        WS_EX_CONTROLPARENT,
        class.as_ptr(),
        wide("Beacon Remote session").as_ptr(),
        WS_CHILD | WS_VISIBLE | WS_CLIPCHILDREN,
        0,
        0,
        client.right,
        client.bottom,
        parent,
        null_mut(),
        instance,
        page.cast(),
    );
    if window.is_null() {
        drop(Box::from_raw(page));
        return Err(io::Error::last_os_error());
    }
    Ok(window)
}

unsafe fn px(page: &Page, value: i32) -> i32 {
    (value as f32 * page.scale).round() as i32
}

unsafe fn make_controls(window: HWND, page: &Page) {
    let instance = GetModuleHandleW(null());
    for id in ALL {
        let label = match id {
            DECLINE => "Decline",
            ALLOW => "Allow once",
            STOP => "Stop sharing",
            PAUSE => "Pause",
            MUTE => "Mute sound",
            SEND => "Send a file…",
            REVOKE => "Turn off files",
            CK_FILES => "Let them send and receive files",
            CK_RECORD => "Let them record this session",
            CK_AUDIO => "Let them hear this computer's sound",
            CARD_VIEW => "View only",
            _ => "View and control",
        };
        CreateWindowExW(
            0,
            wide("BUTTON").as_ptr(),
            wide(label).as_ptr(),
            WS_CHILD | WS_TABSTOP | BS_OWNERDRAW as u32,
            0,
            0,
            px(page, 100),
            px(page, 30),
            window,
            id as usize as _,
            instance,
            null(),
        );
    }
}

/// Places and shows the controls this view needs, and hides the rest.
unsafe fn arrange(window: HWND, page: &mut Page) {
    let view = &page.view;
    let first = view
        .prompt
        .as_ref()
        .filter(|(p, _)| p.kind == PromptKind::First);
    let more = view
        .prompt
        .as_ref()
        .filter(|(p, _)| p.kind == PromptKind::More);
    let session = view.session.as_ref();
    if let Some((prompt, _)) = &view.prompt {
        if prompt.id != page.prompt_id {
            page.prompt_id = prompt.id;
            page.control = false;
            page.files = false;
            page.recording = false;
            page.audio = false;
        }
    }
    let place = |id: i32, x: i32, y: i32, w: i32, h: i32, shown: bool| {
        let control = GetDlgItem(window, id);
        if control.is_null() {
            return;
        }
        MoveWindow(
            control,
            px(page, x),
            px(page, y),
            px(page, w),
            px(page, h),
            1,
        );
        ShowWindow(control, if shown { SW_SHOW } else { SW_HIDE });
    };
    let asked_control = first.is_some_and(|(p, _)| p.control);
    place(CARD_VIEW, 28, 178, 226, 56, asked_control);
    place(CARD_CONTROL, 266, 178, 226, 56, asked_control);
    let top = if asked_control { 250 } else { 186 };
    // What the owner withholds from this person is not offered; the rest closes up.
    let mut row = top;
    for (id, name) in [
        (CK_FILES, "files"),
        (CK_RECORD, "recording"),
        (CK_AUDIO, "audio"),
    ] {
        let offered = first.is_some_and(|(p, _)| !p.withheld.iter().any(|held| held == name));
        place(id, 28, row, 464, 26, offered);
        if offered {
            row += 30;
        }
    }
    place(
        DECLINE,
        28,
        if first.is_some() { 400 } else { 462 },
        226,
        44,
        first.is_some() || more.is_some(),
    );
    place(
        ALLOW,
        266,
        if first.is_some() { 400 } else { 462 },
        226,
        44,
        first.is_some() || more.is_some(),
    );
    set_label(
        window,
        ALLOW,
        if first.is_some_and(|(p, _)| !p.detail.is_empty()) {
            "Allow"
        } else {
            "Allow once"
        },
    );
    let sharing = first.is_none() && session.is_some();
    place(STOP, 28, 204, 464, 52, sharing);
    place(PAUSE, 28, 270, 226, 40, sharing);
    place(
        MUTE,
        266,
        270,
        226,
        40,
        sharing && session.is_some_and(|s| s.audio),
    );
    place(
        SEND,
        28,
        320,
        226,
        40,
        sharing && session.is_some_and(|s| s.files && s.connected && !s.paused),
    );
    place(
        REVOKE,
        266,
        320,
        226,
        40,
        sharing && session.is_some_and(|s| !allowed(s).is_empty()),
    );
    if let Some(session) = session {
        set_label(
            window,
            PAUSE,
            if session.paused { "Resume" } else { "Pause" },
        );
        set_label(
            window,
            MUTE,
            if session.muted {
                "Unmute sound"
            } else {
                "Mute sound"
            },
        );
        set_label(window, REVOKE, &turn_off(&allowed(session)));
    }
}

/// What the person allowed besides seeing and control, in words.
fn allowed(session: &beacon_remote_session::ui_protocol::SessionState) -> Vec<&str> {
    let mut words = Vec::new();
    if session.files {
        words.push("files");
    }
    if session.recording {
        words.push("recording");
    }
    words.extend(session.more.iter().map(String::as_str));
    words
}

/// The one button that takes all of it back.
fn turn_off(words: &[&str]) -> String {
    match words {
        [only] => format!("Turn off {only}"),
        ["files", "recording"] => "Turn off files and recording".into(),
        _ => "Turn off all extras".into(),
    }
}

/// Changes a control's text only when it differs: rewriting the same text repaints an owner-drawn button every tick.
unsafe fn set_label(window: HWND, id: i32, text: &str) {
    let control = GetDlgItem(window, id);
    if control.is_null() {
        return;
    }
    let mut current = [0u16; 128];
    let length = GetWindowTextW(control, current.as_mut_ptr(), current.len() as i32).max(0);
    if String::from_utf16_lossy(&current[..length as usize]) != text {
        SetWindowTextW(control, wide(text).as_ptr());
    }
}

fn clock(milliseconds: u64) -> String {
    let seconds = milliseconds.div_ceil(1000);
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

/// The times on the page, as shown now: until a request declines by itself, and what is left of the session.
fn clocks(view: &View) -> [Option<String>; 2] {
    [
        view.prompt
            .as_ref()
            .map(|prompt| clock(session_hub::time_left(prompt).as_millis() as u64)),
        view.session
            .as_ref()
            .and_then(|session| session.remaining_ms.map(clock)),
    ]
}

/// Whether anything but the times changed. Everybody who watches this screen pays for each redraw, so without a change
/// there is none.
fn differs(before: &View, now: &View) -> bool {
    let timeless = |view: &View| {
        let mut view = view.clone();
        for state in view.session.iter_mut().chain(&mut view.people) {
            state.remaining_ms = state.remaining_ms.map(|_| 0);
        }
        view
    };
    timeless(before) != timeless(now)
}

unsafe fn paint(window: HWND, page: &Page) {
    let mut ps: PAINTSTRUCT = std::mem::zeroed();
    let hdc = BeginPaint(window, &mut ps);
    let mut client = RECT::default();
    GetClientRect(window, &mut client);
    let (w, h) = (client.right, client.bottom);
    let buffer = CreateCompatibleDC(hdc);
    let bitmap = CreateCompatibleBitmap(hdc, w, h);
    let old = SelectObject(buffer, bitmap);
    let p = &page.palette;
    let brush = CreateSolidBrush(ui::colorref(p.window));
    FillRect(
        buffer,
        &RECT {
            left: 0,
            top: 0,
            right: w,
            bottom: h,
        },
        brush,
    );
    DeleteObject(brush);
    if let Some(canvas) = ui::Canvas::new(buffer, page.scale) {
        let view = &page.view;
        let first = view
            .prompt
            .as_ref()
            .filter(|(p, _)| p.kind == PromptKind::First);
        let more = view
            .prompt
            .as_ref()
            .filter(|(p, _)| p.kind == PromptKind::More);
        if let Some((prompt, _)) = first {
            ui::mark(&canvas, p, (28.0, 14.0, 46.0), ui::Mood::Wow, ui::SUN);
            canvas.text(
                "Allow screen sharing?",
                (86.0, 14.0, 406.0, 28.0),
                17.0,
                700,
                p.strong,
                ui::Align::Left,
                true,
            );
            canvas.text(
                &prompt.controller,
                (86.0, 42.0, 406.0, 22.0),
                13.0,
                400,
                p.muted,
                ui::Align::Left,
                true,
            );
            canvas.fill(28.0, 92.0, 464.0, 72.0, 16.0, p.surface);
            canvas.stroke(28.0, 92.0, 464.0, 72.0, 16.0, p.line, 1.0);
            canvas.text(
                &prompt.display,
                (44.0, 100.0, 432.0, 28.0),
                14.0,
                600,
                p.strong,
                ui::Align::Left,
                true,
            );
            let lasts = if prompt.unlimited {
                "Until you stop it"
            } else {
                "For a limited time"
            };
            canvas.text(
                &format!("Session {} · {lasts}", prompt.session),
                (44.0, 128.0, 432.0, 28.0),
                12.5,
                400,
                p.muted,
                ui::Align::Left,
                true,
            );
            // An Allow that counts for later says so above the time left.
            let lasting = !prompt.detail.is_empty();
            if lasting {
                canvas.text(
                    &prompt.detail,
                    (28.0, 348.0, 464.0, 20.0),
                    12.5,
                    600,
                    p.strong,
                    ui::Align::Left,
                    true,
                );
            }
            let left = session_hub::time_left(first.unwrap());
            canvas.text(
                &format!("Declines by itself in {}", clock(left.as_millis() as u64)),
                if lasting {
                    (28.0, 368.0, 464.0, 22.0)
                } else {
                    (28.0, 352.0, 464.0, 38.0)
                },
                12.5,
                400,
                p.muted,
                ui::Align::Left,
                false,
            );
        } else if let Some(session) = &view.session {
            let (mood, body) = if session.paused {
                (ui::Mood::Asleep, ui::SLEEP)
            } else {
                (ui::Mood::Awake, ui::MINT)
            };
            ui::mark(&canvas, p, (28.0, 14.0, 46.0), mood, body);
            canvas.text(
                if session.paused {
                    "Sharing is paused"
                } else {
                    "Your screen is being shared"
                },
                (86.0, 14.0, 406.0, 28.0),
                17.0,
                700,
                p.strong,
                ui::Align::Left,
                true,
            );
            // Two or three names need the room down to the card.
            let several = view.people.len() > 1;
            canvas.text(
                &who(&view.people, &session.controller),
                (86.0, 42.0, 406.0, if several { 48.0 } else { 22.0 }),
                if several { 12.0 } else { 13.0 },
                400,
                p.muted,
                ui::Align::Left,
                !several,
            );
            canvas.fill(28.0, 92.0, 464.0, 96.0, 16.0, p.surface);
            canvas.stroke(28.0, 92.0, 464.0, 96.0, 16.0, p.line, 1.0);
            let access = if session.paused {
                "Screen and input are off"
            } else if !session.connected {
                "Waiting for the viewer to connect"
            } else if session.control && session.driving {
                "Mouse and keyboard control"
            } else if session.control {
                // Someone else has the mouse and keyboard, perhaps the owner through their own connection.
                "Watching only"
            } else {
                "View only"
            };
            canvas.text(
                access,
                (44.0, 100.0, 432.0, 28.0),
                14.0,
                600,
                p.strong,
                ui::Align::Left,
                true,
            );
            let mut extras = allowed(session);
            if session.recording_active {
                if let Some(word) = extras.iter_mut().find(|word| **word == "recording") {
                    *word = "recording now";
                }
            }
            if session.audio && !session.muted {
                extras.push("sound");
            }
            let line = format!(
                "Session {} · {}",
                session.session,
                match session.remaining_ms {
                    Some(ms) => format!("{} left", clock(ms)),
                    None => "until you stop it".into(),
                }
            );
            canvas.text(
                &line,
                (44.0, 128.0, 432.0, 24.0),
                12.5,
                400,
                p.muted,
                ui::Align::Left,
                true,
            );
            canvas.text(
                &if !session.note.is_empty() {
                    session.note.clone()
                } else if extras.is_empty() {
                    "No extra access".to_owned()
                } else {
                    format!("Also allowed: {}", extras.join(", "))
                },
                (44.0, 154.0, 432.0, 24.0),
                12.5,
                400,
                p.muted,
                ui::Align::Left,
                true,
            );
        }
        if let Some((prompt, _)) = more {
            canvas.fill(28.0, 376.0, 464.0, 72.0, 16.0, p.warn_soft);
            canvas.stroke(28.0, 376.0, 464.0, 72.0, 16.0, p.warn_line, 1.0);
            canvas.text(
                "More access requested",
                (44.0, 388.0, 432.0, 24.0),
                14.0,
                700,
                p.strong,
                ui::Align::Left,
                true,
            );
            canvas.text(
                &prompt.detail,
                (44.0, 414.0, 432.0, 28.0),
                12.5,
                400,
                p.text,
                ui::Align::Left,
                true,
            );
        }
    }
    BitBlt(hdc, 0, 0, w, h, buffer, 0, 0, SRCCOPY);
    SelectObject(buffer, old);
    DeleteObject(bitmap);
    DeleteDC(buffer);
    EndPaint(window, &ps);
}

unsafe fn draw_item(page: &Page, item: &DRAWITEMSTRUCT) {
    let w = (item.rcItem.right - item.rcItem.left) as f32 / page.scale;
    let h = (item.rcItem.bottom - item.rcItem.top) as f32 / page.scale;
    let p = &page.palette;
    let brush = CreateSolidBrush(ui::colorref(p.window));
    FillRect(item.hDC, &item.rcItem, brush);
    DeleteObject(brush);
    let Some(canvas) = ui::Canvas::new(item.hDC, page.scale) else {
        return;
    };
    let mut label = [0u16; 128];
    let length = GetWindowTextW(item.hwndItem, label.as_mut_ptr(), label.len() as i32).max(0);
    let label = String::from_utf16_lossy(&label[..length as usize]);
    let flags = ui::State {
        hot: false,
        pressed: item.itemState & ODS_SELECTED != 0,
        focused: item.itemState & ODS_FOCUS != 0,
        disabled: item.itemState & ODS_DISABLED != 0,
    };
    match item.CtlID as i32 {
        CK_FILES => ui::checkbox(&canvas, p, (w, h), &label, page.files, flags),
        CK_RECORD => ui::checkbox(&canvas, p, (w, h), &label, page.recording, flags),
        CK_AUDIO => ui::checkbox(&canvas, p, (w, h), &label, page.audio, flags),
        CARD_VIEW => ui::radio_card(
            &canvas,
            p,
            (w, h),
            &label,
            "They see the screen only",
            !page.control,
            flags,
        ),
        CARD_CONTROL => ui::radio_card(
            &canvas,
            p,
            (w, h),
            &label,
            "Also mouse and keyboard",
            page.control,
            flags,
        ),
        id => ui::button(
            &canvas,
            p,
            (w, h),
            &label,
            match id {
                ALLOW => ui::Role::Primary,
                STOP => ui::Role::Danger,
                _ => ui::Role::Secondary,
            },
            flags,
        ),
    }
}

unsafe extern "system" fn procedure(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if message == WM_NCCREATE {
        let create = &*(lparam as *const CREATESTRUCTW);
        SetWindowLongPtrW(window, GWLP_USERDATA, create.lpCreateParams as isize);
    }
    let page = GetWindowLongPtrW(window, GWLP_USERDATA) as *mut Page;
    if page.is_null() {
        return DefWindowProcW(window, message, wparam, lparam);
    }
    match message {
        WM_CREATE => {
            make_controls(window, &*page);
            arrange(window, &mut *page);
            // A request starts with Decline focused; a running session has nothing focused that could end it.
            if (*page).view.prompt.is_some() {
                SetFocus(GetDlgItem(window, DECLINE));
            }
            SetTimer(window, 7, 200, None);
            return 0;
        }
        // Given the keyboard, a request puts it on Decline; a running session on nothing that could end it.
        WM_SETFOCUS => {
            if session_hub::view().prompt.is_some() {
                SetFocus(GetDlgItem(window, DECLINE));
            }
            return 0;
        }
        WM_ERASEBKGND => return 1,
        WM_PAINT => {
            paint(window, &*page);
            return 0;
        }
        WM_DRAWITEM => {
            draw_item(&*page, &*(lparam as *const DRAWITEMSTRUCT));
            return 1;
        }
        WM_TIMER => {
            let view = session_hub::view();
            let moved = differs(&(*page).view, &view);
            let clocks = clocks(&view);
            let ticked = clocks != (*page).clocks;
            (*page).view = view;
            (*page).clocks = clocks;
            if moved {
                arrange(window, &mut *page);
            }
            if moved || ticked {
                InvalidateRect(window, null(), 0);
            }
            return 0;
        }
        // Enter presses the button that has the focus; on a request with nothing of its own focused, Decline. It never
        // falls through to the window under the page, whose hidden Go offline button would take the computer offline.
        DM_GETDEFID => {
            let focused = GetFocus();
            let own = if !focused.is_null() && GetParent(focused) == window {
                GetDlgCtrlID(focused)
            } else {
                0
            };
            let id = enter_presses(own, (*page).view.prompt.is_some());
            return if id == 0 {
                0
            } else {
                ((DC_HASDEFID << 16) | id as u32) as isize
            };
        }
        WM_COMMAND if (wparam >> 16) == BN_CLICKED as usize => {
            let page = &mut *page;
            match (wparam & 0xffff) as i32 {
                // Escape (the dialog keyboard's cancel): the careful answer to a request. A running session ends only
                // with Stop.
                IDCANCEL_ID => {
                    if let Some((prompt, _)) = &page.view.prompt {
                        session_hub::answer(prompt.id, false, false, false, false, false);
                    }
                }
                CARD_VIEW => page.control = false,
                CARD_CONTROL => page.control = true,
                CK_FILES => page.files = !page.files,
                CK_RECORD => page.recording = !page.recording,
                CK_AUDIO => page.audio = !page.audio,
                DECLINE => {
                    if let Some((prompt, _)) = &page.view.prompt {
                        session_hub::answer(prompt.id, false, false, false, false, false);
                    }
                }
                ALLOW => {
                    if let Some((prompt, _)) = &page.view.prompt {
                        let first = prompt.kind == PromptKind::First;
                        session_hub::answer(
                            prompt.id,
                            true,
                            first && prompt.control && page.control,
                            first && page.files,
                            first && page.recording,
                            first && page.audio,
                        );
                    }
                }
                STOP => session_hub::send(&ToHelper::Stop),
                PAUSE => {
                    let on = !page.view.session.as_ref().is_some_and(|s| s.paused);
                    session_hub::send(&ToHelper::Pause { on });
                }
                MUTE => {
                    let on = !page.view.session.as_ref().is_some_and(|s| s.muted);
                    session_hub::send(&ToHelper::Mute { on });
                }
                REVOKE => session_hub::send(&ToHelper::RevokeExtras),
                SEND => {
                    if let Some(path) = choose_file(window) {
                        session_hub::send(&ToHelper::SendFile {
                            path: path.to_string_lossy().into_owned(),
                        });
                    }
                }
                _ => {}
            }
            // The buttons too: the choice that was left has to go dark.
            RedrawWindow(window, null(), null_mut(), RDW_INVALIDATE | RDW_ALLCHILDREN);
            return 0;
        }
        WM_DESTROY => {
            KillTimer(window, 7);
        }
        WM_NCDESTROY => {
            SetWindowLongPtrW(window, GWLP_USERDATA, 0);
            drop(Box::from_raw(page));
        }
        _ => {}
    }
    DefWindowProcW(window, message, wparam, lparam)
}

/// What Enter presses: the page's own focused button, else Decline on a request, else nothing.
fn enter_presses(focused: i32, request: bool) -> i32 {
    if ALL.contains(&focused) {
        focused
    } else if request {
        DECLINE
    } else {
        0
    }
}

/// The file the person picks to send to the viewer. The helper checks again that sending is allowed.
unsafe fn choose_file(window: HWND) -> Option<std::path::PathBuf> {
    use windows_sys::Win32::UI::Controls::Dialogs::{
        GetOpenFileNameW, OFN_EXPLORER, OFN_FILEMUSTEXIST, OFN_HIDEREADONLY, OFN_PATHMUSTEXIST,
        OPENFILENAMEW,
    };
    let mut buffer = vec![0u16; 32768];
    let title = wide("Choose a file to send");
    let mut dialog: OPENFILENAMEW = std::mem::zeroed();
    dialog.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
    dialog.hwndOwner = window;
    dialog.lpstrFile = buffer.as_mut_ptr();
    dialog.nMaxFile = buffer.len() as u32;
    dialog.lpstrTitle = title.as_ptr();
    dialog.Flags = OFN_EXPLORER | OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_HIDEREADONLY;
    if GetOpenFileNameW(&mut dialog) == 0 {
        return None;
    }
    let length = buffer.iter().position(|unit| *unit == 0)?;
    Some(std::path::PathBuf::from(String::from_utf16_lossy(
        &buffer[..length],
    )))
}

#[cfg(test)]
mod preview {
    use super::*;
    use beacon_remote_session::ui_protocol::{Prompt, SessionState};
    use std::time::Instant;
    use windows_sys::Win32::Graphics::Gdi::{
        CreateCompatibleBitmap, CreateCompatibleDC, GetDC, GetDIBits, ReleaseDC, SelectObject,
        BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS,
    };
    use windows_sys::Win32::Storage::Xps::PrintWindow;
    const PW_RENDERFULLCONTENT: u32 = 2;

    fn prompt(kind: PromptKind) -> Prompt {
        Prompt {
            id: 1,
            kind,
            controller: "helper@example.test".into(),
            session: "S-1A2B".into(),
            display: "Primary display".into(),
            control: kind == PromptKind::First,
            unlimited: false,
            withheld: Vec::new(),
            folder: false,
            detail: "Allow mouse and keyboard for this connection".into(),
            deadline_ms: 120_000,
        }
    }
    #[test]
    fn nothing_new_draws_nothing() {
        let view = |ms, paused| {
            let session = SessionState {
                remaining_ms: Some(ms),
                paused,
                ..state()
            };
            View {
                prompt: None,
                people: vec![session.clone()],
                session: Some(session),
            }
        };
        let before = view(59_900, false);
        assert!(!differs(&before, &view(58_900, false)));
        assert_eq!(clocks(&before), clocks(&view(59_400, false)));
        assert_ne!(clocks(&before), clocks(&view(58_900, false)));
        assert!(differs(&before, &view(59_900, true)));
        assert!(differs(&before, &View::default()));
        // A request that waits counts down although nothing else about it changes.
        let asked = |ago| View {
            prompt: Some((
                prompt(PromptKind::First),
                Instant::now() - std::time::Duration::from_secs(ago),
            )),
            ..View::default()
        };
        assert_ne!(clocks(&asked(1)), clocks(&asked(3)));
    }
    #[test]
    fn everyone_connected_is_named_with_the_driver_first() {
        let person = |name: &str, driving| SessionState {
            controller: name.into(),
            driving,
            ..Default::default()
        };
        assert_eq!(who(&[person("a@x", false)], "a@x"), "a@x");
        assert_eq!(
            who(&[person("a@x", false), person("b@x", true)], "b@x"),
            "2 people: b@x (in control), a@x"
        );
    }
    #[test]
    fn everything_allowed_is_listed_and_can_be_turned_off() {
        let mut session = state();
        assert_eq!(turn_off(&allowed(&session)), "Turn off files");
        session.more = vec!["shared folder".into()];
        assert_eq!(allowed(&session), ["files", "shared folder"]);
        assert_eq!(turn_off(&allowed(&session)), "Turn off all extras");
        session.files = false;
        assert_eq!(turn_off(&allowed(&session)), "Turn off shared folder");
    }
    fn state() -> SessionState {
        SessionState {
            controller: "helper@example.test".into(),
            session: "S-1A2B".into(),
            desktop: true,
            connected: true,
            files: true,
            audio: true,
            remaining_ms: Some(540_000),
            ..Default::default()
        }
    }
    unsafe fn shot(path: &str, view: View) {
        beacon_remote_agent_seed(view);
        let parent = CreateWindowExW(
            0,
            wide("STATIC").as_ptr(),
            wide("preview").as_ptr(),
            WS_OVERLAPPED | WS_VISIBLE,
            100,
            100,
            520,
            560,
            null_mut(),
            null_mut(),
            GetModuleHandleW(null()),
            null(),
        );
        let mut client = RECT::default();
        GetClientRect(parent, &mut client);
        let page = embed(parent, client, 1.0).unwrap();
        let mut msg: MSG = std::mem::zeroed();
        let end = Instant::now() + std::time::Duration::from_millis(900);
        while Instant::now() < end {
            while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let (w, h) = (client.right, client.bottom);
        let screen = GetDC(null_mut());
        let dc = CreateCompatibleDC(screen);
        let bitmap = CreateCompatibleBitmap(screen, w, h);
        SelectObject(dc, bitmap);
        PrintWindow(page, dc, PW_RENDERFULLCONTENT);
        let mut info: BITMAPINFO = std::mem::zeroed();
        info.bmiHeader = BITMAPINFOHEADER {
            biSize: 40,
            biWidth: w,
            biHeight: -h,
            biPlanes: 1,
            biBitCount: 32,
            ..std::mem::zeroed()
        };
        let mut pixels = vec![0u8; (w * h * 4) as usize];
        GetDIBits(
            dc,
            bitmap,
            0,
            h as u32,
            pixels.as_mut_ptr().cast(),
            &mut info,
            DIB_RGB_COLORS,
        );
        ReleaseDC(null_mut(), screen);
        let mut raw = format!(
            "P6
{w} {h}
255
"
        )
        .into_bytes();
        for px in pixels.chunks(4) {
            raw.extend_from_slice(&[px[2], px[1], px[0]]);
        }
        std::fs::write(path, raw).unwrap();
        DestroyWindow(parent);
    }
    fn beacon_remote_agent_seed(view: View) {
        crate::session_hub::seed(view);
    }
    #[test]
    #[ignore = "writes preview images; run by hand"]
    fn preview_screens() {
        let dir = std::env::var("PREVIEW_DIR").unwrap_or_else(|_| ".".into());
        unsafe {
            shot(
                &format!("{dir}/first.ppm"),
                View {
                    prompt: Some((prompt(PromptKind::First), Instant::now())),
                    session: None,
                    people: Vec::new(),
                },
            );
            shot(
                &format!("{dir}/sharing.ppm"),
                View {
                    prompt: None,
                    session: Some(state()),
                    people: Vec::new(),
                },
            );
            let person = |name: &str, driving| SessionState {
                controller: name.into(),
                driving,
                ..state()
            };
            shot(
                &format!("{dir}/people.ppm"),
                View {
                    prompt: None,
                    session: Some(state()),
                    people: vec![
                        person("somebody.with.a.long.name@example.test", true),
                        person("another.person@example.test", false),
                        person("third.person@example.test", false),
                    ],
                },
            );
            shot(
                &format!("{dir}/more.ppm"),
                View {
                    prompt: Some((prompt(PromptKind::More), Instant::now())),
                    session: Some(state()),
                    people: Vec::new(),
                },
            );
        }
    }
}

#[cfg(test)]
mod keyboard {
    use super::*;

    #[test]
    fn enter_presses_the_focused_button_and_never_the_window_behind() {
        assert_eq!(enter_presses(ALLOW, true), ALLOW);
        assert_eq!(enter_presses(DECLINE, true), DECLINE);
        // Nothing of the page's own focused: a request declines; a running session does nothing.
        assert_eq!(enter_presses(0, true), DECLINE);
        assert_eq!(enter_presses(101, true), DECLINE);
        assert_eq!(enter_presses(0, false), 0);
        assert_eq!(enter_presses(STOP, false), STOP);
    }
}
