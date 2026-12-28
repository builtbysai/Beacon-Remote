//! The installer's one window. It changes page instead of opening message boxes: the question, what is happening, and how
//! it ended. It runs on a thread of its own, so it stays responsive while the files are written or Windows asks for approval.
use crate::{
    native_ui as ui,
    question::{self, Question},
};
use std::{
    ptr::{null, null_mut},
    sync::mpsc,
    thread,
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::FillRect,
    System::LibraryLoader::GetModuleHandleW,
    UI::{
        HiDpi::{
            GetDpiForSystem, SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_SYSTEM_AWARE,
        },
        WindowsAndMessaging::*,
    },
};

/// A page is waiting in the message (`lParam` is a boxed [`Page`]).
const SHOW: u32 = WM_APP + 1;

struct Page {
    title: String,
    body: String,
    accept: Option<&'static str>,
    decline: Option<&'static str>,
    caution: bool,
    /// Receives the answer; a page without buttons is acknowledged once it shows.
    reply: mpsc::Sender<bool>,
}

pub struct Window {
    handle: isize,
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(Some(0)).collect()
}

impl Window {
    /// Opens the window. `None` when Windows cannot show one, and then every question is answered no.
    pub fn open() -> Option<Self> {
        let (sender, receiver) = mpsc::channel();
        thread::spawn(move || unsafe { run(&sender) });
        let handle = receiver.recv().ok()?;
        (handle != 0).then_some(Self { handle })
    }
    fn show(
        &self,
        title: &str,
        body: &str,
        (accept, decline): (Option<&'static str>, Option<&'static str>),
        caution: bool,
    ) -> bool {
        let (reply, answer) = mpsc::channel();
        let page = Box::into_raw(Box::new(Page {
            title: title.into(),
            body: body.into(),
            accept,
            decline,
            caution,
            reply,
        }));
        unsafe {
            if PostMessageW(self.handle as _, SHOW, 0, page as LPARAM) == 0 {
                drop(Box::from_raw(page));
                return false;
            }
        }
        answer.recv().unwrap_or(false)
    }
    pub fn ask(&self, title: &str, body: &str, accept: &'static str, caution: bool) -> bool {
        self.show(title, body, (Some(accept), Some("Cancel")), caution)
    }
    /// Says how it ended, until the person closes it.
    pub fn say(&self, title: &str, body: &str) {
        self.show(title, body, (None, Some("Close")), false);
    }
    /// Says what is happening until the next page.
    pub fn working(&self, title: &str, body: &str) {
        self.show(title, body, (None, None), false);
    }
}

unsafe fn run(ready: &mpsc::Sender<isize>) {
    SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_SYSTEM_AWARE);
    let scale = GetDpiForSystem().max(96) as f32 / 96.0;
    let px = |value: i32| (value as f32 * scale).round() as i32;
    let instance = GetModuleHandleW(null());
    let class = wide("BeaconRemoteSetupWindow");
    RegisterClassW(&WNDCLASSW {
        lpfnWndProc: Some(procedure),
        hInstance: instance,
        lpszClassName: class.as_ptr(),
        hCursor: LoadCursorW(null_mut(), IDC_ARROW),
        hIcon: LoadIconW(instance, 1 as _),
        ..Default::default()
    });
    let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_CLIPCHILDREN;
    let mut bounds = RECT {
        left: 0,
        top: 0,
        right: px(480),
        bottom: px(226),
    };
    AdjustWindowRectEx(&mut bounds, style, 0, 0);
    let (w, h) = (bounds.right - bounds.left, bounds.bottom - bounds.top);
    let mut work = RECT::default();
    SystemParametersInfoW(SPI_GETWORKAREA, 0, std::ptr::addr_of_mut!(work).cast(), 0);
    let window = CreateWindowExW(
        0,
        class.as_ptr(),
        wide("Beacon Remote").as_ptr(),
        style,
        work.left + (work.right - work.left - w) / 2,
        work.top + (work.bottom - work.top - h) / 2,
        w,
        h,
        null_mut(),
        null_mut(),
        instance,
        null(),
    );
    if !window.is_null() {
        ui::style_title_bar(window as isize, ui::dark_mode());
        ShowWindow(window, SW_SHOW);
        // Started from the host or Windows Settings, it must not open behind another window.
        SetForegroundWindow(window);
    }
    let _ = ready.send(window as isize);
    let mut message = MSG::default();
    while !window.is_null() && GetMessageW(&mut message, null_mut(), 0, 0) > 0 {
        if message.hwnd == window && message.message == SHOW {
            let page = Box::from_raw(message.lParam as *mut Page);
            // As high as what it says. A page without buttons keeps their room, so the next one does not jump.
            let question = Question {
                title: &page.title,
                body: &page.body,
                accept: page.accept,
                decline: page.decline,
                caution: page.caution,
            };
            let mut bounds = RECT {
                right: px(480),
                bottom: question::height(window, scale, px(480), &question).max(px(200)),
                ..Default::default()
            };
            AdjustWindowRectEx(&mut bounds, style, 0, 0);
            SetWindowPos(
                window,
                null_mut(),
                0,
                0,
                bounds.right - bounds.left,
                bounds.bottom - bounds.top,
                SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
            let answer = if page.accept.is_none() && page.decline.is_none() {
                question::inform(window, scale, &page.title, &page.body).is_ok()
            } else {
                question::ask(window, scale, &question)
            };
            let _ = page.reply.send(answer);
        } else {
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}

unsafe extern "system" fn procedure(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_ERASEBKGND => {
            let mut area = RECT::default();
            GetClientRect(window, &mut area);
            FillRect(wparam as _, &area, ui::surface_brush(ui::palette().window));
            1
        }
        // Closing answers a question no and dismisses a message; work under way is not interrupted halfway.
        WM_CLOSE => {
            question::cancel(window);
            0
        }
        _ => DefWindowProcW(window, message, wparam, lparam),
    }
}
