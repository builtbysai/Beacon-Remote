use beacon_remote_agent::{
    copies, forget_identity, is_paired, local_access, newer_version_page, open_in_browser, pair,
    pair_in_browser,
    pair_link::pairing_link,
    paired_address, paired_server,
    session_hub::{self, View},
    set_copies, HostStatus,
};
use beacon_remote_session::ui_protocol::{Prompt, PromptKind, SessionState, ToHelper};
use gtk4::{self as gtk, gio, glib, prelude::*};
use std::{
    cell::{Cell, RefCell},
    path::PathBuf,
    rc::Rc,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver},
        Arc,
    },
    time::{Duration, Instant},
};

const NAME: &str = "com.builtbysai.BeaconRemote";
const SERVER: &str = "https://remote.builtbysai.com";
const STYLE: &str = "
window.beacon { background: #0e1116; color: #d0d5dd; }
.beacon .title { font-size: 22px; font-weight: 800; color: #f5f7fa; }
.beacon .code { font-family: monospace; font-size: 26px; font-weight: 700; color: #f5f7fa; }
.beacon .quiet { color: #98a2b3; }
.beacon .wrong { color: #ff7468; }
.beacon .card { background: #1a1f28; border-radius: 16px; padding: 16px; }
.beacon button { border-radius: 999px; padding: 10px 20px; font-weight: 700; background: #222833; color: #f5f7fa;
  border: none; box-shadow: none; text-shadow: none; }
.beacon button:hover { background: #2a313d; }
.beacon button.main { background: #3b78f5; }
.beacon button.main:hover { background: #5a8ef8; }
.beacon button.stop { background: #c9302a; }
.beacon button.stop:hover { background: #b32822; }
.beacon button:focus-visible { outline: 2px solid #5a8ef8; outline-offset: 2px; }
.beacon button.link { background: transparent; color: #98a2b3; padding: 6px 10px; }
.beacon entry { background: #151a22; color: #f5f7fa; border-radius: 12px; padding: 8px 12px; border: 1px solid #667085; }
.beacon entry selection { background: #3b78f5; color: #ffffff; }
";

/// What the other threads say to the window.
enum News {
    Host(HostStatus),
    HostEnded(Option<String>),
    /// The code to compare, and the page that asks about it.
    Code(String, String),
    Paired(Result<(), String>),
    /// Where the newer version is.
    Newer(Option<String>),
}

/// What the window shows. It is built anew only when this changes, so a press never lands on something else.
#[derive(Clone, PartialEq)]
enum Page {
    Wayland,
    Setup {
        problem: String,
    },
    /// Opened from the site's link: the server and the code are given, and the person here decides.
    Join {
        server: String,
        code: String,
    },
    Code {
        code: String,
        page: String,
    },
    Resting {
        line: String,
        problem: bool,
        /// Copies to and from the owner's other computers that go on now.
        copying: usize,
    },
    Question {
        prompt: Prompt,
    },
    Sharing {
        people: Vec<SessionState>,
    },
}

struct App {
    window: gtk::ApplicationWindow,
    news: (mpsc::Sender<News>, Receiver<News>),
    page: RefCell<Option<Page>>,
    /// The page shown while there is neither a question nor a session.
    rest: RefCell<Page>,
    clock: RefCell<Option<gtk::Label>>,
    /// The folder chooser of the question on screen. It goes when the question does.
    chooser: RefCell<Option<gtk::FileChooserNative>>,
    running: RefCell<Option<Arc<AtomicBool>>>,
    pairing: RefCell<Option<Arc<AtomicBool>>>,
    alive: Cell<Instant>,
    /// The person pressed Stop or closed the computer's line; the programs that share are ending.
    leaving: Cell<bool>,
    /// The server refused this computer's key: removed from the account, or the clock is wrong.
    refused: Cell<bool>,
    // Where this computer is added next: the server it was removed from, or the usual one.
    server: RefCell<String>,
    newer: RefCell<Option<String>>,
}

pub fn run() -> glib::ExitCode {
    let application = gtk::Application::builder()
        .application_id(NAME)
        .flags(gio::ApplicationFlags::HANDLES_COMMAND_LINE)
        .build();
    let shown: Rc<RefCell<Option<Rc<App>>>> = Rc::default();
    // Started a second time, its words come here, to the one that runs.
    application.connect_command_line(move |application, words| {
        let words: Vec<String> = words
            .arguments()
            .iter()
            .map(|word| word.to_string_lossy().into_owned())
            .collect();
        let first = shown.borrow().is_none();
        let app = shown
            .borrow_mut()
            .get_or_insert_with(|| App::new(application))
            .clone();
        if let Some(link) = words.iter().find_map(|word| pairing_link(word)) {
            app.join(link);
        }
        if !(first && is_paired() && words.iter().any(|word| word == "--quiet")) {
            app.window.present();
        }
        glib::ExitCode::SUCCESS
    });
    application.run()
}

/// Whether this desktop can be shared. Under Wayland a program may not see the screen by itself.
fn on_x11() -> bool {
    std::env::var_os("WAYLAND_DISPLAY").is_none()
        && std::env::var("XDG_SESSION_TYPE").is_ok_and(|kind| kind == "x11")
}

impl App {
    fn new(application: &gtk::Application) -> Rc<Self> {
        let style = gtk::CssProvider::new();
        style.load_from_data(STYLE);
        // What is not named above (check boxes, the caret) follows the same dark window.
        if let Some(settings) = gtk::Settings::default() {
            settings.set_gtk_application_prefer_dark_theme(true);
        }
        if let Some(display) = gtk::gdk::Display::default() {
            gtk::style_context_add_provider_for_display(
                &display,
                &style,
                gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
            );
        }
        let window = gtk::ApplicationWindow::builder()
            .application(application)
            .title("Beacon Remote")
            .icon_name("beacon-remote")
            .default_width(420)
            .resizable(false)
            .hide_on_close(true)
            .build();
        // The desktop's own windows, such as the one to choose a file, keep their look.
        window.add_css_class("beacon");
        let app = Rc::new(Self {
            window,
            news: mpsc::channel(),
            page: RefCell::default(),
            rest: RefCell::new(Page::Setup {
                problem: String::new(),
            }),
            clock: RefCell::default(),
            chooser: RefCell::default(),
            running: RefCell::default(),
            pairing: RefCell::default(),
            alive: Cell::new(Instant::now()),
            leaving: Cell::new(false),
            refused: Cell::new(false),
            server: RefCell::new(SERVER.into()),
            newer: RefCell::default(),
        });
        // While the screen is shared, the window with Stop cannot be put away, only made small.
        // Otherwise it stays online without a window, and one that is offline ends.
        let closing = Rc::downgrade(&app);
        app.window.connect_close_request(move |window| {
            if session_hub::view().active() {
                window.minimize();
                return glib::Propagation::Stop;
            }
            let online = closing.upgrade().is_some_and(|app| {
                app.running.borrow().is_some() || app.pairing.borrow().is_some()
            });
            if let (false, Some(application)) = (online, window.application()) {
                application.quit();
            }
            glib::Propagation::Proceed
        });
        let stop = gio::SimpleAction::new("stop", None);
        stop.connect_activate(|_, _| session_hub::send(&ToHelper::Stop));
        application.add_action(&stop);
        if !on_x11() {
            *app.rest.borrow_mut() = Page::Wayland;
        } else if is_paired() {
            app.go_online();
        }
        app.look_for_newer();
        app.look();
        let again = Rc::downgrade(&app);
        glib::timeout_add_local(Duration::from_millis(200), move || {
            let Some(app) = again.upgrade() else {
                return glib::ControlFlow::Break;
            };
            app.look();
            glib::ControlFlow::Continue
        });
        app
    }

    fn rest(&self, page: Page) {
        *self.rest.borrow_mut() = page;
    }
    fn resting(&self, line: &str, problem: bool) {
        self.rest(Page::Resting {
            line: line.into(),
            problem,
            copying: 0,
        });
    }

    fn join(&self, (server, code): (Option<String>, String)) {
        if on_x11() && !is_paired() && self.pairing.borrow().is_none() {
            self.rest(Page::Join {
                server: server.unwrap_or_else(|| SERVER.into()),
                code,
            });
        }
    }

    /// Once a day, and soon after this computer has been added.
    fn look_for_newer(&self) {
        let news = self.news.0.clone();
        std::thread::spawn(move || loop {
            if news.send(News::Newer(newer_version_page())).is_err() {
                return;
            }
            let minutes = if is_paired() { 24 * 60 } else { 1 };
            std::thread::sleep(Duration::from_secs(minutes * 60));
        });
    }

    fn go_online(&self) {
        self.refused.set(false);
        self.resting("Connecting…", false);
        let cancel = Arc::new(AtomicBool::new(false));
        *self.running.borrow_mut() = Some(cancel.clone());
        let (status, statuses) = mpsc::sync_channel(8);
        let news = self.news.0.clone();
        std::thread::spawn(move || {
            for status in statuses {
                let _ = news.send(News::Host(status));
            }
        });
        let news = self.news.0.clone();
        std::thread::spawn(move || {
            let ended = beacon_remote_agent::run(cancel, status);
            let _ = news.send(News::HostEnded(ended.err().map(|error| error.to_string())));
        });
    }

    fn go_offline(&self) {
        if let Some(cancel) = self.running.borrow().as_ref() {
            cancel.store(true, Ordering::Release);
            self.resting("Going offline…", false);
        }
    }

    /// With a code from the site it joins at once; without one the browser asks.
    fn add(&self, server: String, name: String, code: Option<String>) {
        let cancel = Arc::new(AtomicBool::new(false));
        *self.pairing.borrow_mut() = Some(cancel.clone());
        self.resting(
            if code.is_some() {
                "Adding this computer…"
            } else {
                "Opening your browser…"
            },
            false,
        );
        let news = self.news.0.clone();
        std::thread::spawn(move || {
            let shown = news.clone();
            let added = match code {
                Some(code) => pair(&server, &name, code),
                None => pair_in_browser(&server, &name, &cancel, move |code, page| {
                    let _ = shown.send(News::Code(code, page));
                }),
            };
            let _ = news.send(News::Paired(added.map_err(|error| error.to_string())));
        });
    }

    /// Five times a second: what is new, the sign of life for the programs that share, and the page.
    fn look(self: &Rc<Self>) {
        while let Ok(news) = self.news.1.try_recv() {
            match news {
                News::Host(HostStatus::Online) => self.resting("Online", false),
                News::Host(HostStatus::Connecting) => self.resting("Connecting…", false),
                News::Host(HostStatus::Retrying) => {
                    self.resting("No connection. Trying again…", true)
                }
                News::Host(_) => {}
                News::HostEnded(problem) => {
                    *self.running.borrow_mut() = None;
                    match problem {
                        // Removed by its owner; the program is taking out what is left (see below).
                        Some(problem) if problem.starts_with("Identity rejected") => {
                            self.refused.set(true);
                            self.resting(
                                "This computer was removed from the account, or its clock is wrong",
                                true,
                            );
                        }
                        Some(problem) => self.resting(&problem, true),
                        None => self.resting("Offline", false),
                    }
                }
                News::Newer(page) => {
                    *self.newer.borrow_mut() = page;
                    // Shown with the page it belongs to.
                    if matches!(*self.page.borrow(), Some(Page::Resting { .. })) {
                        *self.page.borrow_mut() = None;
                    }
                }
                News::Code(code, page) => self.rest(Page::Code { code, page }),
                News::Paired(Ok(())) => {
                    *self.pairing.borrow_mut() = None;
                    set_autostart(true);
                    self.go_online();
                }
                News::Paired(Err(problem)) => {
                    *self.pairing.borrow_mut() = None;
                    self.rest(Page::Setup {
                        problem: if problem == "Cancelled" {
                            String::new()
                        } else {
                            problem
                        },
                    });
                }
            }
        }
        let idle = self.running.borrow().is_none() && self.pairing.borrow().is_none();
        let resting = matches!(*self.rest.borrow(), Page::Resting { .. });
        if idle && resting && !is_paired() {
            set_autostart(false);
            self.rest(Page::Setup {
                problem: "This computer was removed from the account".into(),
            });
        }
        // From here and nowhere else: a window that hangs could not show Stop, so sharing has to end with it.
        if self.alive.get().elapsed() >= Duration::from_secs(1) {
            self.alive.set(Instant::now());
            session_hub::alive();
        }
        let view = session_hub::view();
        self.tell_time(&view);
        let page = self.page_for(view);
        if self.page.borrow().as_ref() != Some(&page) {
            self.show(page);
        }
    }

    fn page_for(&self, view: View) -> Page {
        if let Some((mut prompt, _)) = view.prompt {
            prompt.deadline_ms = 0;
            return Page::Question { prompt };
        }
        if view.people.is_empty() {
            self.leaving.set(false);
            let mut page = self.rest.borrow().clone();
            if let Page::Resting { copying, .. } = &mut page {
                *copying = copies::going();
            }
            return page;
        }
        Page::Sharing {
            people: view
                .people
                .into_iter()
                .map(|person| SessionState {
                    remaining_ms: person.remaining_ms.map(|_| 0),
                    ..person
                })
                .collect(),
        }
    }

    fn tell_time(&self, view: &View) {
        let clock = self.clock.borrow();
        let Some(clock) = clock.as_ref() else {
            return;
        };
        let text = match (&view.prompt, &view.session) {
            (Some(prompt), _) => format!(
                "Declines by itself in {}",
                minutes(session_hub::time_left(prompt).as_millis() as u64)
            ),
            (None, Some(session)) => lasts(session),
            _ => return,
        };
        if clock.text() != text {
            clock.set_text(&text);
        }
    }

    fn show(self: &Rc<Self>, page: Page) {
        let before = self.page.replace(Some(page.clone()));
        *self.clock.borrow_mut() = None;
        if let Some(chooser) = self.chooser.take() {
            chooser.destroy();
        }
        let content = gtk::Box::new(gtk::Orientation::Vertical, 14);
        for side in [
            gtk::Widget::set_margin_top,
            gtk::Widget::set_margin_bottom,
            gtk::Widget::set_margin_start,
            gtk::Widget::set_margin_end,
        ] {
            side(content.upcast_ref(), 24);
        }
        match &page {
            Page::Wayland => {
                content.append(&line("Not on this desktop yet", "title"));
                content.append(&line(
                    "This computer runs Wayland. Sign out, and choose an “X11” or “Xorg” desktop when you sign in.",
                    "quiet",
                ));
            }
            Page::Setup { problem } => self.setup(&content, problem),
            Page::Join { server, code } => self.joining(&content, server, code),
            Page::Code { code, page } => {
                content.append(&line("Approve it in your browser", "title"));
                content.append(&line("The page shows this code:", "quiet"));
                content.append(&line(code, "code"));
                let page = page.clone();
                content.append(&button("Open the page again", "", move || {
                    open_in_browser(&page)
                }));
                let app = self.clone();
                content.append(&button("Cancel", "link", move || {
                    if let Some(cancel) = app.pairing.borrow().as_ref() {
                        cancel.store(true, Ordering::Release);
                    }
                }));
            }
            Page::Resting {
                line: said,
                problem,
                copying,
            } => self.home(&content, said, *problem, *copying),
            Page::Question { prompt } => self.question(&content, prompt),
            Page::Sharing { people } => self.sharing(&content, people),
        }
        self.window.set_child(Some(&content));
        // A question comes to the front once, and so does the start of sharing; nothing after that does.
        let asks = matches!(page, Page::Question { .. });
        let shares = |page: &Page| matches!(page, Page::Sharing { .. });
        if asks || (shares(&page) && !before.as_ref().is_some_and(shares)) {
            self.window.set_visible(true);
            self.window.present();
        }
        self.announce(&page);
        self.tell_time(&session_hub::view());
    }

    /// The desktop's own notice, which stays reachable when the window is behind others.
    fn announce(&self, page: &Page) {
        let Some(application) = self.window.application() else {
            return;
        };
        let notice = match page {
            Page::Question { prompt } => {
                let notice = gio::Notification::new("Someone asks to see this screen");
                notice.set_body(Some(&prompt.controller));
                notice.set_priority(gio::NotificationPriority::Urgent);
                notice
            }
            Page::Sharing { people } => {
                let notice = gio::Notification::new("Your screen is being shared");
                notice.set_body(Some(&who(people)));
                notice.add_button("Stop", "app.stop");
                notice
            }
            _ => {
                application.withdraw_notification("sharing");
                return;
            }
        };
        application.send_notification(Some("sharing"), &notice);
    }

    fn joining(self: &Rc<Self>, content: &gtk::Box, server: &str, code: &str) {
        content.append(&line("Add this computer?", "title"));
        content.append(&line(
            &format!("It joins the account on {server} that made the code {code}."),
            "quiet",
        ));
        let name = name_box(content);
        let (app, server, code) = (self.clone(), server.to_owned(), code.to_owned());
        content.append(&button("Add this computer", "main", move || {
            app.add(
                server.clone(),
                name.text().trim().into(),
                Some(code.clone()),
            );
        }));
        let app = self.clone();
        content.append(&button("Not now", "link", move || {
            app.rest(Page::Setup {
                problem: String::new(),
            })
        }));
    }

    fn setup(self: &Rc<Self>, content: &gtk::Box, problem: &str) {
        content.append(&line("Add this computer", "title"));
        let name = name_box(content);
        let address = self.server.borrow().clone();
        let server = gtk::Entry::builder().text(&address).build();
        let other = gtk::Expander::builder()
            .label("Your own server")
            .expanded(address != SERVER)
            .build();
        other.set_child(Some(&server));
        content.append(&other);
        if !problem.is_empty() {
            content.append(&line(problem, "wrong"));
        }
        let app = self.clone();
        content.append(&button("Continue in browser", "main", move || {
            app.add(server.text().trim().into(), name.text().trim().into(), None);
        }));
    }

    fn home(self: &Rc<Self>, content: &gtk::Box, said: &str, problem: bool, copying: usize) {
        content.append(&line(said, if problem { "wrong" } else { "title" }));
        if self.pairing.borrow().is_some() {
            return;
        }
        if let Some(server) = paired_server() {
            content.append(&line(&server, "quiet"));
        }
        if let Some(page) = self.newer.borrow().clone() {
            content.append(&button("Get the new version", "main", move || {
                open_in_browser(&page)
            }));
        }
        if self.refused.get() {
            let app = self.clone();
            content.append(&button("Add it again", "main", move || {
                if let Some(address) = paired_address() {
                    app.server.replace(address.trim_end_matches('/').into());
                }
                let problem = forget_identity()
                    .err()
                    .map(|error| error.to_string())
                    .unwrap_or_default();
                app.refused.set(false);
                app.rest(Page::Setup { problem });
            }));
        }
        let start = gtk::CheckButton::with_label("Open when I sign in");
        start.set_active(autostart().is_some_and(|file| file.exists()));
        start.connect_toggled(|start| set_autostart(start.is_active()));
        content.append(&start);
        let between = gtk::CheckButton::with_label("Copies between my devices");
        between.set_active(local_access().copies);
        between.connect_toggled(|between| {
            let on = between.is_active();
            if on != local_access().copies && set_copies(on).is_err() {
                between.set_active(!on);
            }
        });
        content.append(&between);
        if copying > 0 {
            let text = if copying == 1 {
                "Stop the copy".to_owned()
            } else {
                format!("Stop {copying} copies")
            };
            content.append(&button(&text, "stop", copies::stop_all));
        }
        let app = self.clone();
        let running = self.running.borrow().is_some();
        content.append(&button(
            if running { "Go offline" } else { "Go online" },
            // Refused by the server, going online only fails again.
            if running || self.refused.get() {
                ""
            } else {
                "main"
            },
            move || {
                if running {
                    app.go_offline();
                } else {
                    app.go_online();
                }
            },
        ));
    }

    fn question(self: &Rc<Self>, content: &gtk::Box, prompt: &Prompt) {
        let first = prompt.kind == PromptKind::First;
        content.append(&line(
            if first {
                "Allow screen sharing?"
            } else {
                "More access requested"
            },
            "title",
        ));
        content.append(&line(&prompt.controller, ""));
        let (control, files, recording) = (
            gtk::CheckButton::with_label("Use the mouse and keyboard"),
            gtk::CheckButton::with_label("Send and receive files"),
            gtk::CheckButton::with_label("Record this session"),
        );
        if first {
            content.append(&line(
                &format!(
                    "{} · {}",
                    prompt.display,
                    if prompt.unlimited {
                        "until you stop it"
                    } else {
                        "for a limited time"
                    }
                ),
                "quiet",
            ));
            let choices = gtk::Box::new(gtk::Orientation::Vertical, 8);
            choices.add_css_class("card");
            choices.append(&line("They can see the screen, and:", "quiet"));
            if prompt.control {
                // Asked for by name, so it starts on, as on Windows.
                control.set_active(true);
                choices.append(&control);
            }
            for (choice, name) in [(&files, "files"), (&recording, "recording")] {
                if !prompt.withheld.iter().any(|withheld| withheld == name) {
                    choices.append(choice);
                }
            }
            content.append(&choices);
        } else {
            content.append(&line(&prompt.detail, "card"));
        }
        let time = line("", "quiet");
        content.append(&time);
        *self.clock.borrow_mut() = Some(time);
        let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        buttons.set_homogeneous(true);
        let id = prompt.id;
        let decline = button("Decline", "", move || {
            session_hub::answer(id, false, false, false, false, false)
        });
        let asked_control = prompt.control;
        let app = self.clone();
        let folder = prompt.folder;
        let allow = button(
            if first {
                "Allow"
            } else if folder {
                "Choose a folder"
            } else {
                "Allow once"
            },
            "main",
            move || {
                if folder {
                    // One at a time: pressed again, the same question gets a new chooser.
                    let chooser = choose(
                        &app.window,
                        "Show them this folder",
                        "Allow once",
                        true,
                        move |path| {
                            // A mistyped name, or the whole disk, is never shown: the question stays.
                            if path.is_dir() && path.parent().is_some() {
                                session_hub::allow_folder(id, path);
                            }
                        },
                    );
                    if let Some(before) = app.chooser.replace(Some(chooser)) {
                        before.destroy();
                    }
                    return;
                }
                session_hub::answer(
                    id,
                    true,
                    first && asked_control && control.is_active(),
                    first && files.is_active(),
                    first && recording.is_active(),
                    false,
                )
            },
        );
        buttons.append(&decline);
        buttons.append(&allow);
        content.append(&buttons);
        // Enter must not allow by accident what came up while someone was typing.
        GtkWindowExt::set_focus(&self.window, Some(&decline));
        let window = self.window.clone();
        glib::idle_add_local_once(move || GtkWindowExt::set_focus(&window, Some(&decline)));
    }

    fn sharing(self: &Rc<Self>, content: &gtk::Box, people: &[SessionState]) {
        let Some(session) = people.iter().find(|one| one.driving).or(people.first()) else {
            return;
        };
        content.append(&line(
            if session.paused {
                "Sharing is paused"
            } else {
                "Your screen is being shared"
            },
            "title",
        ));
        content.append(&line(&who(people), ""));
        content.append(&line(
            if session.paused {
                "Screen and input are off"
            } else if !session.connected {
                "Waiting for the viewer to connect"
            } else if session.control {
                "Mouse and keyboard control"
            } else {
                "View only"
            },
            "quiet",
        ));
        let extras = extras(people);
        if !extras.is_empty() {
            content.append(&line(
                &format!("Also allowed: {}", extras.join(", ")),
                "quiet",
            ));
        }
        if !session.note.is_empty() {
            content.append(&line(&session.note, "quiet"));
        }
        let time = line("", "quiet");
        content.append(&time);
        *self.clock.borrow_mut() = Some(time);
        if self.leaving.get() {
            content.append(&line("Stopping…", "quiet"));
            return;
        }
        let app = self.clone();
        content.append(&button("Stop sharing", "stop", move || {
            app.leaving.set(true);
            session_hub::send(&ToHelper::Stop);
        }));
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        row.set_homogeneous(true);
        let on = !session.paused;
        row.append(&button(
            if on { "Pause" } else { "Resume" },
            "",
            move || session_hub::send(&ToHelper::Pause { on }),
        ));
        if people.iter().any(|one| one.files) {
            let window = self.window.clone();
            row.append(&button("Send a file", "", move || {
                choose(&window, "Send a file", "Send", false, |path| {
                    session_hub::send(&ToHelper::SendFile {
                        path: path.to_string_lossy().into_owned(),
                    })
                });
            }));
        }
        content.append(&row);
        if !extras.is_empty() {
            content.append(&button(
                &format!("Turn off {}", extras.join(" and ")),
                "link",
                || session_hub::send(&ToHelper::RevokeExtras),
            ));
        }
        GtkWindowExt::set_focus(&self.window, gtk::Widget::NONE);
    }
}

#[allow(deprecated)] // Its successor needs GTK 4.10, which Debian 12 and Raspberry Pi OS do not have.
fn choose(
    window: &gtk::ApplicationWindow,
    title: &str,
    yes: &str,
    folder: bool,
    chosen: impl Fn(PathBuf) + 'static,
) -> gtk::FileChooserNative {
    let chooser = gtk::FileChooserNative::new(
        Some(title),
        Some(window),
        if folder {
            gtk::FileChooserAction::SelectFolder
        } else {
            gtk::FileChooserAction::Open
        },
        Some(yes),
        None,
    );
    // GTK keeps no hold of it itself.
    let kept = RefCell::new(Some(chooser.clone()));
    chooser.connect_response(move |chooser, answer| {
        if answer == gtk::ResponseType::Accept {
            if let Some(path) = chooser.file().and_then(|file| file.path()) {
                chosen(path);
            }
        }
        kept.take();
    });
    chooser.show();
    chooser
}

fn name_box(content: &gtk::Box) -> gtk::Entry {
    content.append(&line("Name", "quiet"));
    let name = gtk::Entry::builder()
        .text(rustix::system::uname().nodename().to_string_lossy())
        .max_length(80)
        .build();
    content.append(&name);
    name
}

fn line(text: &str, class: &str) -> gtk::Label {
    let label = gtk::Label::builder()
        .label(text)
        .wrap(true)
        .wrap_mode(gtk::pango::WrapMode::WordChar)
        .xalign(0.0)
        .max_width_chars(44)
        .build();
    if !class.is_empty() {
        label.add_css_class(class);
    }
    label
}

fn button(text: &str, class: &str, pressed: impl Fn() + 'static) -> gtk::Button {
    let button = gtk::Button::with_label(text);
    if !class.is_empty() {
        button.add_css_class(class);
    }
    button.connect_clicked(move |_| pressed());
    button
}

fn who(people: &[SessionState]) -> String {
    let several = people.len() > 1;
    people
        .iter()
        .map(|person| {
            if several && person.driving {
                format!("{} (in control)", person.controller)
            } else {
                person.controller.clone()
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn extras(people: &[SessionState]) -> Vec<&'static str> {
    let mut words = Vec::new();
    if people.iter().any(|one| one.files) {
        words.push("files");
    }
    if people.iter().any(|one| one.recording) {
        words.push("recording");
    }
    if people
        .iter()
        .any(|one| one.more.iter().any(|more| more == "shared folder"))
    {
        words.push("shared folder");
    }
    words
}

fn minutes(milliseconds: u64) -> String {
    let seconds = milliseconds.div_ceil(1000);
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

fn lasts(session: &SessionState) -> String {
    match session.remaining_ms {
        Some(left) => format!("Session {} · {} left", session.session, minutes(left)),
        None => format!("Session {} · until you stop it", session.session),
    }
}

fn autostart() -> Option<PathBuf> {
    Some(glib::user_config_dir().join("autostart/beacon-remote.desktop"))
}

/// Every desktop starts what is in this folder when the person signs in.
fn set_autostart(on: bool) {
    let Some(file) = autostart() else {
        return;
    };
    if !on {
        let _ = std::fs::remove_file(file);
        return;
    }
    if let Some(folder) = file.parent() {
        let _ = std::fs::create_dir_all(folder);
    }
    let _ = std::fs::write(
        file,
        "[Desktop Entry]\nType=Application\nName=Beacon Remote\nExec=beacon-remote --quiet\nTryExec=beacon-remote\nIcon=beacon-remote\n",
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn person(name: &str, driving: bool, files: bool) -> SessionState {
        SessionState {
            controller: name.into(),
            session: "S-1A2B".into(),
            driving,
            files,
            ..Default::default()
        }
    }

    #[test]
    fn everyone_who_sees_the_screen_is_named_with_what_they_may_do() {
        let both = [
            person("a@x.test", false, true),
            person("b@x.test", true, false),
        ];
        assert_eq!(who(&both), "a@x.test, b@x.test (in control)");
        assert_eq!(who(&both[1..]), "b@x.test");
        assert_eq!(extras(&both), ["files"]);
    }

    #[test]
    fn time_is_told_in_minutes() {
        assert_eq!(minutes(61_001), "1:02");
        assert_eq!(
            lasts(&person("a", true, false)),
            "Session S-1A2B · until you stop it"
        );
    }
}
