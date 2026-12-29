//! A question or message shown as a page inside the window that asks it (ADR 0059), instead of a message box on top of
//! it. Included by the host program and by the installer.
//!
//! The careful answer is the default: it has the keyboard focus, and Escape, closing the window, or anything else taking
//! the window over all give it.
#![allow(clippy::missing_safety_doc)]
#![allow(dead_code)]
use crate::native_ui as ui;
use std::{
    io,
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::{
        DrawTextW, FillRect, GetDC, ReleaseDC, SelectObject, SetBkMode, SetTextColor, DT_CALCRECT,
        DT_NOPREFIX, DT_WORDBREAK, HFONT, TRANSPARENT,
    },
    System::{LibraryLoader::GetModuleHandleW, SystemServices::SS_NOPREFIX},
    UI::{
        Controls::{DRAWITEMSTRUCT, ODS_FOCUS, ODS_SELECTED},
        Input::KeyboardAndMouse::{GetFocus, IsWindowEnabled, SetFocus},
        WindowsAndMessaging::*,
    },
};

const CLASS: &str = "BeaconRemoteQuestionPage";
const TITLE: i32 = 201;
const BODY: i32 = 202;
const ACCEPT: i32 = 203;
/// `IDCANCEL`, so Escape reaches it through the dialog keyboard handling.
const DECLINE: i32 = 2;

/// What a page says and offers. Without buttons it only informs, until something replaces it.
#[derive(Clone, Copy)]
pub struct Question<'a> {
    pub title: &'a str,
    pub body: &'a str,
    pub accept: Option<&'a str>,
    pub decline: Option<&'a str>,
    /// Accepting removes or loosens something: the button says so by its colour.
    pub caution: bool,
}

/// Sent to a window by [`ask_from`]; the window answers it with [`answer`].
pub const ASK: u32 = WM_APP + 9;
struct Waiting {
    title: String,
    body: String,
    accept: String,
    decline: String,
}
/// Kept here rather than in the message, so a message from anywhere else asks nothing and points at nothing.
static WAITING: std::sync::Mutex<Option<Waiting>> = std::sync::Mutex::new(None);

/// Asks inside `window` from another thread and waits for the answer. No when the window is gone. Without `accept` it
/// only tells, and waits until it is closed.
pub fn ask_from(window: isize, title: &str, body: &str, accept: &str, decline: &str) -> bool {
    *WAITING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Waiting {
        title: title.into(),
        body: body.into(),
        accept: accept.into(),
        decline: decline.into(),
    });
    unsafe { SendMessageW(window as HWND, ASK, 0, 0) == 1 }
}
/// The window's side of [`ask_from`].
pub unsafe fn answer(window: HWND, scale: f32) -> LRESULT {
    let waiting = WAITING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .take();
    let Some(waiting) = waiting else { return 0 };
    LRESULT::from(ask(
        window,
        scale,
        &Question {
            title: &waiting.title,
            body: &waiting.body,
            accept: Some(waiting.accept.as_str()).filter(|label| !label.is_empty()),
            decline: Some(&waiting.decline),
            caution: false,
        },
    ))
}

struct Page {
    palette: ui::Palette,
    scale: f32,
    fonts: [HFONT; 3],
    caution: bool,
    accepted: *mut Option<bool>,
    covered: Vec<HWND>,
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(Some(0)).collect()
}

/// The page open in `parent`, if there is one.
pub unsafe fn open_in(parent: HWND) -> HWND {
    FindWindowExW(parent, null_mut(), wide(CLASS).as_ptr(), null())
}

/// Closes a page open in `parent`; a question still waiting there is answered no.
pub unsafe fn dismiss(parent: HWND) {
    let page = open_in(parent);
    if !page.is_null() {
        DestroyWindow(page);
    }
}

/// Closes a page that waits for an answer, with the careful one. A page that only informs stays.
pub unsafe fn cancel(parent: HWND) {
    let page = open_in(parent);
    if !page.is_null() {
        SendMessageW(
            page,
            WM_COMMAND,
            DECLINE as usize | (BN_CLICKED as usize) << 16,
            0,
        );
    }
}

unsafe fn covered_children(parent: HWND) -> Vec<HWND> {
    unsafe extern "system" fn collect(child: HWND, list: LPARAM) -> i32 {
        (*(list as *mut Vec<HWND>)).push(child);
        1
    }
    let mut children: Vec<HWND> = Vec::new();
    EnumChildWindows(
        parent,
        Some(collect),
        std::ptr::addr_of_mut!(children) as LPARAM,
    );
    // A child's own visibility, not whether its parent happens to be on screen yet.
    children.retain(|&child| {
        GetParent(child) == parent && GetWindowLongPtrW(child, GWL_STYLE) as u32 & WS_VISIBLE != 0
    });
    children
}

unsafe fn text_height(window: HWND, font: HFONT, text: &[u16], width: i32) -> i32 {
    let mut bounds = RECT {
        right: width,
        ..Default::default()
    };
    let dc = GetDC(window);
    let previous = SelectObject(dc, font as _);
    DrawTextW(
        dc,
        text.as_ptr(),
        -1,
        &mut bounds,
        DT_CALCRECT | DT_WORDBREAK | DT_NOPREFIX,
    );
    SelectObject(dc, previous);
    ReleaseDC(window, dc);
    bounds.bottom
}

fn lines(text: &str) -> Vec<u16> {
    wide(&text.replace("\r\n", "\n").replace('\n', "\r\n"))
}

/// How high a window `width` wide has to be for this page, for a window that shows nothing else.
#[allow(dead_code)] // Only the installer's window is one.
pub unsafe fn height(window: HWND, scale: f32, width: i32, question: &Question) -> i32 {
    let px = |value: i32| (value as f32 * scale).round() as i32;
    let mut y = px(28);
    for (text, size, weight) in [(question.title, 20, 700), (question.body, 14, 400)] {
        let font = ui::gdi_font(px(size), weight);
        y += text_height(window, font, &lines(text), width - px(56)) + px(16);
        ui::delete_font(font);
    }
    y + px(8 + 44 + 28)
}

/// Shows `question` over everything in `parent`, whose controls come back when the page closes.
/// `accepted` receives the answer; it must outlive the page.
unsafe fn open(
    parent: HWND,
    scale: f32,
    question: &Question,
    accepted: *mut Option<bool>,
) -> io::Result<HWND> {
    dismiss(parent);
    let instance = GetModuleHandleW(null());
    let class = wide(CLASS);
    // Registered once for the life of the process; later pages reuse it.
    RegisterClassW(&WNDCLASSW {
        lpfnWndProc: Some(procedure),
        hInstance: instance,
        lpszClassName: class.as_ptr(),
        hCursor: LoadCursorW(null_mut(), IDC_ARROW),
        ..std::mem::zeroed()
    });
    let mut client = RECT::default();
    GetClientRect(parent, &mut client);
    let px = |value: i32| (value as f32 * scale).round() as i32;
    let page = Box::into_raw(Box::new(Page {
        palette: ui::palette(),
        scale,
        fonts: [
            ui::gdi_font(px(20), 700),
            ui::gdi_font(px(14), 400),
            ui::gdi_font(px(14), 600),
        ],
        caution: question.caution,
        accepted,
        covered: Vec::new(),
    }));
    let window = CreateWindowExW(
        WS_EX_CONTROLPARENT,
        class.as_ptr(),
        wide(question.title).as_ptr(),
        WS_CHILD | WS_CLIPCHILDREN,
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
        let error = io::Error::last_os_error();
        for font in (*page).fonts {
            ui::delete_font(font);
        }
        drop(Box::from_raw(page));
        return Err(error);
    }
    let width = client.right - px(56);
    let mut y = px(28);
    for (id, text, font) in [
        (TITLE, question.title, (*page).fonts[0]),
        (BODY, question.body, (*page).fonts[1]),
    ] {
        let text = lines(text);
        let high = text_height(window, font, &text, width);
        let control = CreateWindowExW(
            0,
            wide("STATIC").as_ptr(),
            text.as_ptr(),
            WS_CHILD | WS_VISIBLE | SS_NOPREFIX,
            px(28),
            y,
            width,
            high + px(4),
            window,
            id as usize as _,
            instance,
            null(),
        );
        SendMessageW(control, WM_SETFONT, font as usize, 0);
        y += high + px(16);
    }
    y += px(8);
    // The careful answer first, as on the sharing page. One button alone takes the whole row.
    let buttons: Vec<(i32, &str)> = [(DECLINE, question.decline), (ACCEPT, question.accept)]
        .into_iter()
        .filter_map(|(id, label)| label.map(|label| (id, label)))
        .collect();
    let gap = px(12);
    let each = (width - gap * (buttons.len() as i32 - 1)) / buttons.len().max(1) as i32;
    for (index, (id, label)) in buttons.iter().enumerate() {
        let control = CreateWindowExW(
            0,
            wide("BUTTON").as_ptr(),
            wide(label).as_ptr(),
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_OWNERDRAW as u32,
            px(28) + index as i32 * (each + gap),
            y,
            each,
            px(44),
            window,
            *id as usize as _,
            instance,
            null(),
        );
        SendMessageW(control, WM_SETFONT, (*page).fonts[2] as usize, 0);
    }
    (*page).covered = covered_children(parent)
        .into_iter()
        .filter(|&child| child != window)
        .collect();
    for &child in &(*page).covered {
        ShowWindow(child, SW_HIDE);
    }
    SetWindowPos(
        window,
        HWND_TOP,
        0,
        0,
        0,
        0,
        SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
    );
    if let Some((id, _)) = buttons.first() {
        SetFocus(GetDlgItem(window, *id));
    }
    Ok(window)
}

/// Says something without asking, until [`dismiss`] or the next page.
pub unsafe fn inform(parent: HWND, scale: f32, title: &str, body: &str) -> io::Result<()> {
    open(
        parent,
        scale,
        &Question {
            title,
            body,
            accept: None,
            decline: None,
            caution: false,
        },
        null_mut(),
    )
    .map(drop)
}

/// Asks inside `parent` and waits for the answer while the window keeps working. True only when the person accepted and
/// `parent` still exists: after false, a caller owned by `parent` must check that it does before touching its state.
pub unsafe fn ask(parent: HWND, scale: f32, question: &Question) -> bool {
    let focused = GetFocus();
    let mut accepted = None;
    let Ok(page) = open(parent, scale, question, &mut accepted) else {
        return false;
    };
    let mut message = MSG::default();
    while IsWindow(page) != 0 {
        let result = GetMessageW(&mut message, null_mut(), 0, 0);
        if result <= 0 {
            if result == 0 {
                // The program is closing: leave that for the loop outside.
                PostQuitMessage(message.wParam as i32);
            }
            if IsWindow(page) != 0 {
                DestroyWindow(page);
            }
            return false;
        }
        if IsDialogMessageW(page, &message) == 0 {
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
    if IsWindow(parent) == 0 {
        return false;
    }
    if IsWindow(focused) != 0 && IsWindowVisible(focused) != 0 && IsWindowEnabled(focused) != 0 {
        SetFocus(focused);
    }
    accepted == Some(true)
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
        WM_ERASEBKGND => {
            let mut area = RECT::default();
            GetClientRect(window, &mut area);
            FillRect(
                wparam as _,
                &area,
                ui::surface_brush((*page).palette.window),
            );
            return 1;
        }
        WM_CTLCOLORSTATIC => {
            let p = &(*page).palette;
            let color = if GetDlgCtrlID(lparam as HWND) == TITLE {
                p.strong
            } else {
                p.text
            };
            SetTextColor(wparam as _, ui::colorref(color));
            SetBkMode(wparam as _, TRANSPARENT as i32);
            return ui::surface_brush(p.window) as isize;
        }
        WM_DRAWITEM => {
            let item = &*(lparam as *const DRAWITEMSTRUCT);
            let page = &*page;
            FillRect(
                item.hDC,
                &item.rcItem,
                ui::surface_brush(page.palette.window),
            );
            let mut label = [0u16; 128];
            let length = GetWindowTextW(item.hwndItem, label.as_mut_ptr(), label.len() as i32);
            if let Some(canvas) = ui::Canvas::new(item.hDC, page.scale) {
                ui::button(
                    &canvas,
                    &page.palette,
                    (
                        (item.rcItem.right - item.rcItem.left) as f32 / page.scale,
                        (item.rcItem.bottom - item.rcItem.top) as f32 / page.scale,
                    ),
                    &String::from_utf16_lossy(&label[..length.max(0) as usize]),
                    match item.CtlID as i32 {
                        ACCEPT if page.caution => ui::Role::Danger,
                        ACCEPT => ui::Role::Primary,
                        _ => ui::Role::Secondary,
                    },
                    ui::State {
                        hot: false,
                        pressed: item.itemState & ODS_SELECTED != 0,
                        focused: item.itemState & ODS_FOCUS != 0,
                        disabled: false,
                    },
                );
            }
            return 1;
        }
        // Enter presses the button that has the focus, which starts on the careful one.
        DM_GETDEFID => {
            let focused = GetDlgCtrlID(GetFocus());
            let id = if focused == ACCEPT { ACCEPT } else { DECLINE };
            return ((DC_HASDEFID << 16) | id as u32) as isize;
        }
        WM_COMMAND if (wparam >> 16) == BN_CLICKED as usize => {
            let id = (wparam & 0xffff) as i32;
            // Escape sends the careful answer's id even where the page has no such button.
            let answers = id == ACCEPT || id == DECLINE;
            if answers && !(*page).accepted.is_null() {
                *(*page).accepted = Some(id == ACCEPT);
                DestroyWindow(window);
            }
            return 0;
        }
        WM_DESTROY => {
            for child in std::mem::take(&mut (*page).covered) {
                if IsWindow(child) != 0 {
                    ShowWindow(child, SW_SHOW);
                }
            }
        }
        WM_NCDESTROY => {
            SetWindowLongPtrW(window, GWLP_USERDATA, 0);
            let page = Box::from_raw(page);
            for font in page.fonts {
                ui::delete_font(font);
            }
        }
        _ => {}
    }
    DefWindowProcW(window, message, wparam, lparam)
}

#[cfg(test)]
mod tests {
    use super::*;

    unsafe fn parent() -> (HWND, HWND) {
        let make = |class: &str, style: u32, parent: HWND| {
            CreateWindowExW(
                0,
                wide(class).as_ptr(),
                wide("parent").as_ptr(),
                style,
                0,
                0,
                500,
                400,
                parent,
                null_mut(),
                GetModuleHandleW(null()),
                null(),
            )
        };
        let parent = make("STATIC", WS_OVERLAPPED, null_mut());
        (parent, make("BUTTON", WS_CHILD | WS_VISIBLE, parent))
    }
    const QUESTION: Question = Question {
        title: "Remove it?",
        body: "First line.\n\nSecond line.",
        accept: Some("Remove"),
        decline: Some("Keep"),
        caution: true,
    };
    unsafe fn shown(child: HWND) -> bool {
        GetWindowLongPtrW(child, GWL_STYLE) as u32 & WS_VISIBLE != 0
    }

    /// Only the accept button accepts. The careful button, Escape, being replaced and the window closing do not, and the
    /// controls the question covered come back.
    #[test]
    fn only_the_accept_button_accepts_and_the_window_comes_back() {
        unsafe {
            for (action, accepted) in [("accept", true), ("decline", false), ("dismiss", false)] {
                let (parent, child) = parent();
                // Queued on this thread, so it is handled once the question is up and waiting.
                extern "system" fn act(parent: HWND, _: u32, id: usize, _: u32) {
                    unsafe {
                        KillTimer(parent, id);
                        let page = open_in(parent);
                        assert!(!page.is_null());
                        assert!(GetWindow(parent, GW_CHILD) == page);
                        match id {
                            1 => SendMessageW(page, WM_COMMAND, ACCEPT as usize, 0),
                            2 => SendMessageW(page, WM_COMMAND, DECLINE as usize, 0),
                            3 => {
                                dismiss(parent);
                                0
                            }
                            _ => DestroyWindow(parent) as isize,
                        };
                    }
                }
                let id = match action {
                    "accept" => 1,
                    "decline" => 2,
                    _ => 3,
                };
                SetTimer(parent, id, 10, Some(act));
                assert_eq!(ask(parent, 1.0, &QUESTION), accepted, "{action}");
                assert!(open_in(parent).is_null());
                assert!(shown(child), "{action}");
                // The window goes away under the question.
                SetTimer(parent, 4, 10, Some(act));
                assert!(!ask(parent, 1.0, &QUESTION));
                assert_eq!(IsWindow(parent), 0);
            }
        }
    }

    #[test]
    fn a_question_starts_on_the_careful_answer_and_covers_the_window() {
        unsafe {
            let (parent, child) = parent();
            let mut answer = None;
            let page = open(parent, 1.0, &QUESTION, &mut answer).unwrap();
            assert!(!shown(child));
            assert_eq!(
                SendMessageW(page, DM_GETDEFID, 0, 0) as i32 & 0xffff,
                DECLINE
            );
            dismiss(parent);
            assert_eq!(answer, None);
            assert!(shown(child));
            DestroyWindow(parent);
        }
    }
}
