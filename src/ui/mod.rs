//! The manager window.
use adw::prelude::*;
use anyhow::Result;
use canva_linux::config::{Config, Display, Gpu, ProgramUpdates};
use canva_linux::diagnostics::{self, Report};
use canva_linux::paths::{Lock, Paths};
use canva_linux::runtime::{self, Runtime};
use canva_linux::update::{self, State, Updater};
use canva_linux::{desktop, feed, graphics, installer, launcher, prefix, redact, APP_ID};
use gtk::{gio, glib};
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};

/// Set when an update has replaced this program.
static REPLACED: AtomicBool = AtomicBool::new(false);

struct Ui {
    paths: Paths,
    window: adw::ApplicationWindow,
    toasts: adw::ToastOverlay,
    stack: adw::ViewStack,
    busy: gtk::Revealer,
    busy_label: gtk::Label,
    hero: adw::StatusPage,
    primary: gtk::Button,
    stop: gtk::Button,
    rows: [adw::ActionRow; 5],
    installed_only: RefCell<Vec<gtk::Widget>>,
    rollback: RefCell<Option<gtk::Widget>>,
    runtime_rollback: RefCell<Option<gtk::Widget>>,
    /// Says that a new version of this program waits.
    banner: adw::Banner,
    program: adw::ActionRow,
    program_back: RefCell<Option<gtk::Widget>>,
    program_kind: Option<update::Kind>,
    checks: adw::PreferencesGroup,
    check_rows: RefCell<Vec<adw::ActionRow>>,
    host: adw::ActionRow,
    installed: Cell<bool>,
    working: Cell<bool>,
}

pub fn run(paths: Paths) -> ExitCode {
    let app = adw::Application::builder().application_id(APP_ID).build();
    app.connect_startup(|_| {
        adw::StyleManager::default().set_color_scheme(adw::ColorScheme::ForceDark);
        let css = gtk::CssProvider::new();
        css.load_from_string(include_str!("style.css"));
        if let Some(d) = gtk::gdk::Display::default() {
            gtk::style_context_add_provider_for_display(&d, &css, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
        }
    });
    app.connect_activate(move |app| match app.active_window() {
        Some(w) => w.present(),
        None => Ui::build(app, paths.clone()),
    });
    // Arguments were already read.
    let result = app.run_with_args::<&str>(&[]);
    // Only now: while this window exists, a new one would just bring it to the front.
    drop(app);
    if REPLACED.load(Ordering::Relaxed) {
        let _ = Command::new(canva_linux::PACKAGED[0]).stdin(Stdio::null()).spawn();
    }
    if result == glib::ExitCode::SUCCESS {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

fn row(title: &str, subtitle: &str) -> adw::ActionRow {
    adw::ActionRow::builder().title(title).subtitle(subtitle).use_markup(false).subtitle_lines(3).build()
}

fn group(title: &str, rows: &[&adw::ActionRow]) -> adw::PreferencesGroup {
    let g = adw::PreferencesGroup::builder().title(title).build();
    rows.iter().for_each(|r| g.add(*r));
    g
}

fn capital(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

fn ago(t: u64) -> String {
    glib::DateTime::from_unix_local(t as i64).and_then(|d| d.format("%x %H:%M")).map(Into::into).unwrap_or_default()
}

impl Ui {
    fn build(app: &adw::Application, paths: Paths) {
        let stack = adw::ViewStack::new();
        let primary = gtk::Button::builder().css_classes(["suggested-action", "pill"]).halign(gtk::Align::Center).build();
        let stop = gtk::Button::builder().label("Stop Darling").css_classes(["pill"]).visible(false).build();
        let buttons = gtk::Box::builder().spacing(12).halign(gtk::Align::Center).build();
        buttons.append(&primary);
        buttons.append(&stop);
        let hero = adw::StatusPage::builder().icon_name(APP_ID).child(&buttons).build();
        hero.add_css_class("compact");
        let busy_label = gtk::Label::builder().ellipsize(gtk::pango::EllipsizeMode::End).build();
        let busy_box = gtk::Box::builder().spacing(12).halign(gtk::Align::Center).margin_top(8).margin_bottom(8).build();
        busy_box.append(&gtk::Spinner::builder().spinning(true).build());
        busy_box.append(&busy_label);
        let ui = Rc::new(Self {
            window: adw::ApplicationWindow::builder()
                .application(app)
                .title("Canva for Linux")
                .default_width(720)
                .default_height(780)
                .width_request(360)
                .height_request(420)
                .build(),
            toasts: adw::ToastOverlay::new(),
            busy: gtk::Revealer::builder().child(&busy_box).build(),
            busy_label,
            hero,
            primary,
            stop,
            rows: [
                row("Darling", "…"),
                row("Graphics", "…"),
                row("Web page sandbox", "…"),
                row("Last launch", "…"),
                row("Sign-in links", "…"),
            ],
            installed_only: Default::default(),
            rollback: Default::default(),
            runtime_rollback: Default::default(),
            banner: adw::Banner::builder().button_label("Install").build(),
            program: row("Version", ""),
            program_back: Default::default(),
            program_kind: update::Kind::detect(),
            checks: adw::PreferencesGroup::builder().title("Checks").build(),
            check_rows: Default::default(),
            host: row("This computer", "…"),
            installed: Cell::new(false),
            working: Cell::new(false),
            stack,
            paths,
        });
        ui.pages();
        let u = ui.clone();
        ui.primary.connect_clicked(move |_| if u.installed.get() { u.launch() } else { u.install_latest(false) });
        let u = ui.clone();
        ui.stop.connect_clicked(move |_| {
            u.ask("Stop Darling?", "Canva closes at once. Changes it has not saved are lost.", "Stop", |u| {
                u.task(|p, c, _| {
                    launcher::stop(p, c)?;
                    Ok(String::new())
                })
            });
        });
        ui.window.present();
        ui.refresh();
        let c = Config::load(&ui.paths).unwrap_or_default();
        if !launcher::is_running(&ui.paths) {
            if feed::check_due(&ui.paths, &c) {
                ui.install_latest(true);
            } else if c.program_updates == ProgramUpdates::Automatic {
                ui.update_program(true);
            }
        }
        let u = ui.clone();
        ui.banner.connect_button_clicked(move |_| if u.program_kind.is_some() { u.update_program(false) } else { u.open_releases() });
        ui.look_for_program();
        let u = Rc::downgrade(&ui);
        glib::timeout_add_seconds_local(15 * 60, move || match u.upgrade() {
            Some(u) => {
                u.look_for_program();
                glib::ControlFlow::Continue
            }
            None => glib::ControlFlow::Break,
        });
        // Notices that Canva was closed, without watching all the time.
        let u = Rc::downgrade(&ui);
        ui.window.connect_is_active_notify(move |w| {
            if let (true, Some(u)) = (w.is_active(), u.upgrade()) {
                u.refresh()
            }
        });
    }

    fn page(&self, name: &str, title: &str, icon: &str, groups: &[&adw::PreferencesGroup]) {
        let page = adw::PreferencesPage::new();
        groups.iter().for_each(|g| page.add(*g));
        self.stack.add_titled_with_icon(&page, Some(name), title, icon);
    }

    fn action(
        self: &Rc<Self>,
        title: &str,
        subtitle: &str,
        button: &str,
        class: Option<&str>,
        f: impl Fn(&Rc<Self>) + 'static,
    ) -> adw::ActionRow {
        let r = row(title, subtitle);
        let b = gtk::Button::builder().label(button).valign(gtk::Align::Center).build();
        if let Some(c) = class {
            b.add_css_class(c);
        }
        let u = self.clone();
        b.connect_clicked(move |_| f(&u));
        r.add_suffix(&b);
        r.set_activatable_widget(Some(&b));
        r
    }

    fn pages(self: &Rc<Self>) {
        let top = adw::PreferencesGroup::new();
        top.add(&self.hero);
        self.page("home", "Canva", "go-home-symbolic", &[&top, &group("Status", &self.rows.iter().collect::<Vec<_>>())]);

        let choose = "Choose…";
        let install = self.action("Update", "From Canva's own release server. Also done once a day by itself", "Check now", None, |u| {
            u.install_latest(false)
        });
        let file =
            self.action("Install from a file", "A macOS disk image (.dmg) that you already have", choose, None, |u| u.choose_image());
        let repair = self.action("Repair", "Verifies every file and restores the menu entry", "Repair", None, |u| {
            u.task(|p, _, _| Ok(format!("{} {}", installer::repair(p)?, "files are intact")))
        });
        let back = self.action("Earlier version", "The one that was replaced last", "Go back", None, |u| {
            u.task(|p, c, _| Ok(format!("Canva {}", installer::rollback(p, c)?.version)))
        });
        let folder = self.action("Files", "Installation and log folders", "Open", None, |u| u.show_folder(&u.paths.data));
        let logs =
            self.action("Log", "Credentials are removed before anything is written", "Open", None, |u| u.show_folder(&u.paths.logs()));
        let remove = self.action("Uninstall", "Your sign-in and local data are kept", "Uninstall", Some("destructive-action"), |u| {
            u.ask("Uninstall Canva?", "The prefix with your sign-in stays, and is used again if you reinstall.", "Uninstall", |u| {
                u.task(|p, c, _| {
                    installer::uninstall(p, c, false)?;
                    Ok("Canva was removed".into())
                })
            })
        });
        let backup = self.action("Backup", "Contains your signed-in session: keep it private", "Create", None, |u| {
            u.task(|p, c, _| {
                Ok(format!("{} {}", "Saved:", prefix::backup(p, &Runtime::find(p, c)?)?.file_name().unwrap_or_default().to_string_lossy()))
            })
        });
        let restore = self.action("Restore", "The present prefix is moved aside, not deleted", choose, None, |u| {
            let start = u.paths.backups();
            u.choose_file("Backup", "*.tar.zst", Some(start), |u, f| {
                u.task(move |p, c, _| {
                    prefix::restore(p, &Runtime::find(p, c)?, &f)?;
                    Ok("The prefix was restored".into())
                })
            });
        });
        let add = self.action("Add a Darling build", "A tar archive with bin/darling", choose, None, |u| {
            u.choose_file("Darling", "*.tar*", None, |u, f| {
                u.task(move |p, c, say| {
                    let stem = f.file_name().and_then(|n| n.to_str()).and_then(|n| n.split(".tar").next()).unwrap_or("darling");
                    let name: String = stem.chars().map(|c| if c.is_ascii_alphanumeric() || "._-".contains(c) { c } else { '-' }).collect();
                    let _lock = Lock::acquire(p)?;
                    if let Ok(r) = Runtime::find(p, c) {
                        r.require_stopped()?;
                    }
                    say("Unpacking");
                    runtime::add(p, &f, &name)?;
                    Ok(format!("{} {name}", "Using"))
                })
            })
        });
        let old = self.action("Earlier Darling build", "If the present one does not work", "Go back", None, |u| {
            u.task(|p, c, _| {
                let _lock = Lock::acquire(p)?;
                Runtime::find(p, c)?.require_stopped()?;
                Ok(format!("{} {}", "Using", runtime::rollback(p)?))
            })
        });
        let check = self.action("New versions", "", "Check now", None, |u| {
            u.task(|p, _, say| {
                let u = Updater::official();
                Ok(match u.prepare(p, say)? {
                    Some(r) if u.kind.is_some() => format!("Version {} is ready to install", r.version),
                    Some(r) => format!("Version {} is available", r.version),
                    None => "This is the newest version".into(),
                })
            })
        });
        check.set_subtitle(&format!("From {}, {}", update::SITE.trim_start_matches("https://"), Updater::official().trust()));
        let program_back = self.action("Earlier version", "The one that the last update replaced", "Go back", None, |u| {
            u.ask("Go back to the earlier version?", "Your settings, Canva and your sign-in stay.", "Go back", |u| {
                u.replace_program(false, |p, c, say| Updater::official().rollback(p, c, say).map(Some))
            })
        });
        let matching = self.action("Matching Darling build", "The one that belongs to this version", "Get", None, |u| {
            u.task(|p, c, say| {
                Ok(match Updater::official().update_runtime(p, c, say)? {
                    Some(n) => format!("Using {n}"),
                    None => "It is in use already".into(),
                })
            })
        });
        let history = self.action("Earlier updates", "", "Show", None, |u| {
            let events: Vec<_> = State::load(&u.paths).history.iter().rev().map(|e| format!("{}\n{}", ago(e.at), e.describe())).collect();
            let text = if events.is_empty() { "None yet".into() } else { events.join("\n\n") };
            let d = adw::AlertDialog::new(Some("Updates of Canva for Linux"), Some(&text));
            d.add_response("ok", "Close");
            d.present(Some(&u.window));
        });
        *self.program_back.borrow_mut() = Some(program_back.clone().upcast());
        *self.installed_only.borrow_mut() = [&repair, &remove, &backup].map(|r| r.clone().upcast()).into();
        *self.rollback.borrow_mut() = Some(back.clone().upcast());
        *self.runtime_rollback.borrow_mut() = Some(old.clone().upcast());
        self.page(
            "manage",
            "Manage",
            "applications-system-symbolic",
            &[
                &group("Canva", &[&install, &file, &repair, &back, &folder, &logs, &remove]),
                &group("Data", &[&backup, &restore]),
                &group("Darling", &[&matching, &add, &old]),
                &group("Canva for Linux", &[&self.program, &check, &program_back, &history]),
            ],
        );
        self.settings();

        let copy = self.action("Report", "Without credentials, for a bug report", "Copy", None, |u| {
            let (p, u) = (u.paths.clone(), u.clone());
            glib::spawn_future_local(async move {
                let text = gio::spawn_blocking(move || diagnostics::report_json(&p, &Config::load(&p).unwrap_or_default()))
                    .await
                    .unwrap_or_default();
                u.window.clipboard().set_text(&text);
                u.toast("Copied");
            });
        });
        self.page("diagnostics", "Diagnostics", "system-search-symbolic", &[&group("System", &[&self.host, &copy]), &self.checks]);

        let header = adw::HeaderBar::builder()
            .title_widget(&adw::ViewSwitcher::builder().stack(&self.stack).policy(adw::ViewSwitcherPolicy::Wide).build())
            .build();
        let about = gtk::Button::builder().icon_name("help-about-symbolic").tooltip_text("About").build();
        let w = self.window.clone();
        about.connect_clicked(move |_| adw::AboutDialog::builder()
            .application_name("Canva for Linux").application_icon(APP_ID).version(env!("CARGO_PKG_VERSION")).license_type(gtk::License::Gpl30)
            .website("https://github.com/Canva-for-Linux/canva-linux")
            .comments("Unofficial. Not made, endorsed or supported by Canva or Apple. It runs your own copy of the macOS app through Darling.")
            .build().present(Some(&w)));
        header.pack_end(&about);
        let view = adw::ToolbarView::new();
        view.add_top_bar(&header);
        view.add_top_bar(&self.banner);
        view.add_top_bar(&self.busy);
        view.set_content(Some(&self.stack));
        let bar = adw::ViewSwitcherBar::builder().stack(&self.stack).build();
        view.add_bottom_bar(&bar);
        self.toasts.set_child(Some(&view));
        self.window.set_content(Some(&self.toasts));
        // On a narrow window the switcher moves to the bottom.
        let narrow = adw::Breakpoint::new(adw::BreakpointCondition::parse("max-width: 600sp").expect("valid condition"));
        narrow.add_setter(&bar, "reveal", Some(&true.to_value()));
        narrow.add_setter(&header, "title-widget", Some(&None::<gtk::Widget>.to_value()));
        self.window.add_breakpoint(narrow);
    }

    fn settings(self: &Rc<Self>) {
        let now = Config::load(&self.paths).unwrap_or_default();
        let combo = |title: &str, sub: &str, items: &[&str], selected: usize| {
            adw::ComboRow::builder().title(title).subtitle(sub).model(&gtk::StringList::new(items)).selected(selected as u32).build()
        };
        let auto = "Automatic";
        let display = combo("Display", "Automatic uses Wayland when the session has it", &[auto, "Wayland", "X11"], now.display as usize);
        let gpu = combo("Graphics", "Automatic uses the graphics card, and software if that fails", &[auto, "Software"], now.gpu as usize);
        let scales = [None, Some(1.0), Some(1.25), Some(1.5), Some(1.75), Some(2.0)];
        let scale = combo(
            "Scale",
            "",
            &[auto, "100 %", "125 %", "150 %", "175 %", "200 %"],
            scales.iter().position(|s| *s == now.scale).unwrap_or(0),
        );
        let missing = adw::SwitchRow::builder()
            .title("List missing macOS functions")
            .subtitle("For developers; slows the start")
            .active(now.collect_missing_symbols)
            .build();
        let update = adw::SwitchRow::builder()
            .title("Update Canva automatically")
            .subtitle("Once a day, when this window opens or Canva closes")
            .active(now.auto_update)
            .build();
        let change = |f: Box<dyn Fn(&mut Config)>| {
            let u = self.clone();
            move || {
                let saved = Config::load(&u.paths).and_then(|mut c| {
                    f(&mut c);
                    c.save(&u.paths)
                });
                match saved {
                    Ok(()) => u.toast("Saved. Launch settings apply from the next start"),
                    Err(e) => u.failed(&format!("{e:#}")),
                }
            }
        };
        let r = display.clone();
        let f = change(Box::new(move |c| c.display = [Display::Auto, Display::Wayland, Display::X11][r.selected().min(2) as usize]));
        display.connect_selected_notify(move |_| f());
        let r = gpu.clone();
        let p = self.paths.clone();
        let f = change(Box::new(move |c| {
            c.gpu = [Gpu::Auto, Gpu::Software][r.selected().min(1) as usize];
            let _ = graphics::forget(&p);
        }));
        gpu.connect_selected_notify(move |_| f());
        let r = scale.clone();
        let f = change(Box::new(move |c| c.scale = scales[r.selected().min(5) as usize]));
        scale.connect_selected_notify(move |_| f());
        let r = missing.clone();
        let f = change(Box::new(move |c| c.collect_missing_symbols = r.is_active()));
        missing.connect_active_notify(move |_| f());
        let r = update.clone();
        let f = change(Box::new(move |c| c.auto_update = r.is_active()));
        update.connect_active_notify(move |_| f());
        let program = combo(
            "Updates of Canva for Linux",
            "This program itself. Automatic installs when Canva is closed, and asks for your password",
            &["Off", "Tell me", auto],
            now.program_updates as usize,
        );
        let hours = [6, 24, 24 * 7];
        let interval = combo(
            "Look for them",
            "",
            &["Every 6 hours", "Once a day", "Once a week"],
            hours.iter().position(|h| *h >= now.program_update_hours).unwrap_or(2),
        );
        let r = program.clone();
        let f = change(Box::new(move |c| {
            c.program_updates = [ProgramUpdates::Off, ProgramUpdates::Notify, ProgramUpdates::Automatic][r.selected().min(2) as usize]
        }));
        program.connect_selected_notify(move |_| f());
        let r = interval.clone();
        let f = change(Box::new(move |c| c.program_update_hours = hours[r.selected().min(2) as usize]));
        interval.connect_selected_notify(move |_| f());
        let up = adw::PreferencesGroup::builder().title("Updates").build();
        up.add(&update);
        up.add(&program);
        up.add(&interval);
        let g = adw::PreferencesGroup::builder().title("Launch").build();
        g.add(&display);
        g.add(&gpu);
        g.add(&scale);
        let d = adw::PreferencesGroup::builder().title("Diagnosis").build();
        d.add(&missing);
        self.page("settings", "Settings", "preferences-system-symbolic", &[&up, &g, &d]);
    }

    fn toast(&self, text: &str) {
        if !text.is_empty() {
            self.toasts.add_toast(adw::Toast::builder().title(glib::markup_escape_text(text)).build());
        }
    }

    fn failed(&self, text: &str) {
        let d = adw::AlertDialog::new(Some("That did not work"), Some(&redact::redact(text)));
        d.add_response("ok", "Close");
        d.present(Some(&self.window));
    }

    fn ask(self: &Rc<Self>, title: &str, body: &str, yes: &str, f: impl Fn(&Rc<Self>) + 'static) {
        let d = adw::AlertDialog::new(Some(title), Some(body));
        d.add_responses(&[("no", "Cancel"), ("yes", yes)]);
        d.set_response_appearance("yes", adw::ResponseAppearance::Destructive);
        d.set_default_response(Some("no"));
        d.set_close_response("no");
        let u = self.clone();
        d.connect_response(Some("yes"), move |_, _| f(&u));
        d.present(Some(&self.window));
    }

    /// Runs `f` on another thread, one at a time, and shows its progress and result.
    fn task(self: &Rc<Self>, f: impl FnOnce(&Paths, &Config, &dyn Fn(&str)) -> Result<String> + Send + 'static) {
        if self.working.replace(true) {
            return;
        }
        let (tx, rx) = async_channel::unbounded::<String>();
        self.busy_label.set_text("Working…");
        self.busy.set_reveal_child(true);
        self.stack.set_sensitive(false);
        let (u, p) = (self.clone(), self.paths.clone());
        glib::spawn_future_local(async move {
            let work = gio::spawn_blocking(move || {
                let c = Config::load(&p)?;
                f(&p, &c, &|m| {
                    let _ = tx.send_blocking(m.into());
                })
            });
            while let Ok(m) = rx.recv().await {
                u.busy_label.set_text(&format!("{m}…"));
            }
            let result = work.await;
            u.busy.set_reveal_child(false);
            u.stack.set_sensitive(true);
            u.working.set(false);
            match result {
                Ok(Ok(m)) => u.toast(&m),
                Ok(Err(e)) => u.failed(&format!("{e:#}")),
                Err(_) => u.failed("The operation ended unexpectedly."),
            }
            u.refresh();
        });
    }

    fn choose_file(self: &Rc<Self>, kind: &str, pattern: &str, start: Option<PathBuf>, f: impl FnOnce(&Rc<Self>, PathBuf) + 'static) {
        let filter = gtk::FileFilter::new();
        filter.set_name(Some(kind));
        filter.add_pattern(pattern);
        let d = gtk::FileDialog::builder().default_filter(&filter).build();
        if let Some(s) = start.filter(|s| s.is_dir()) {
            d.set_initial_folder(Some(&gio::File::for_path(s)));
        }
        let u = self.clone();
        d.open(Some(&self.window), gio::Cancellable::NONE, move |r| {
            if let Some(p) = r.ok().and_then(|f| f.path()) {
                f(&u, p)
            }
        });
    }

    fn install_latest(self: &Rc<Self>, quiet: bool) {
        self.task(move |p, c, say| match feed::Feed::official().install_latest(p, c, say) {
            Ok(Some(r)) => Ok(format!("Installed Canva {}", r.version)),
            Ok(None) => Ok(if quiet { String::new() } else { "Canva is up to date".into() }),
            // An automatic check must not interrupt: being offline is normal.
            Err(e) if quiet => Ok(format!("No update: {e:#}")),
            Err(e) => Err(e),
        });
    }

    /// Looks for a new version of this program and downloads it, without disturbing anything else.
    fn look_for_program(self: &Rc<Self>) {
        self.show_program();
        let c = Config::load(&self.paths).unwrap_or_default();
        if !update::due(&self.paths, &c) {
            return;
        }
        let (u, p) = (self.clone(), self.paths.clone());
        glib::spawn_future_local(async move {
            // Being offline is normal, and "Check now" shows errors.
            if let Ok(Err(e)) = gio::spawn_blocking(move || Updater::official().prepare(&p, &|_| {})).await {
                eprintln!("No update of Canva for Linux: {}", redact::redact(&format!("{e:#}")));
            }
            u.show_program();
        });
    }

    fn show_program(&self) {
        let state = State::load(&self.paths);
        let how = if self.program_kind.is_some() { "" } else { " · built from source" };
        self.program.set_subtitle(&format!("{}{how}", update::VERSION));
        if let Some(v) = &state.available {
            self.banner.set_title(&format!("Canva for Linux {} is available", glib::markup_escape_text(v)));
            self.banner.set_button_label(Some(if self.program_kind.is_some() { "Install" } else { "Open" }));
        }
        self.banner.set_revealed(state.available.is_some() && state.available != state.held);
        if let Some(w) = &*self.program_back.borrow() {
            w.set_sensitive(self.program_kind.is_some() && state.previous(update::VERSION).is_some());
        }
    }

    fn open_releases(&self) {
        gtk::UriLauncher::new(&format!("{}/releases", update::SITE)).launch(Some(&self.window), gio::Cancellable::NONE, |_| {});
    }

    fn update_program(self: &Rc<Self>, automatic: bool) {
        self.replace_program(automatic, move |p, c, say| {
            let u = Updater::official();
            if automatic {
                u.automatic(p, c, say)
            } else {
                u.update(p, c, say)
            }
        });
    }

    /// Replaces this program and starts the new one in its place.
    fn replace_program(
        self: &Rc<Self>,
        quiet: bool,
        f: impl FnOnce(&Paths, &Config, &dyn Fn(&str)) -> Result<Option<String>> + Send + 'static,
    ) {
        let (tx, rx) = async_channel::bounded(1);
        self.task(move |p, c, say| match f(p, c, say)? {
            Some(v) => {
                let _ = tx.send_blocking(());
                Ok(format!("Canva for Linux {v} is installed"))
            }
            None => Ok(if quiet { String::new() } else { "This is the newest version".into() }),
        });
        let u = self.clone();
        glib::spawn_future_local(async move {
            if let (Ok(()), Some(app)) = (rx.recv().await, u.window.application()) {
                REPLACED.store(true, Ordering::Relaxed);
                app.quit();
            }
        });
    }

    fn choose_image(self: &Rc<Self>) {
        self.choose_file("macOS disk image", "*.dmg", None, |u, f| {
            u.task(move |p, c, say| {
                Ok(format!("{} Canva {}", "Installed", installer::install(p, c, &f, installer::Signer::MustBeCanva, &|m| say(m))?.version))
            })
        });
    }

    fn show_folder(&self, dir: &Path) {
        let l = gtk::FileLauncher::new(Some(&gio::File::for_path(dir)));
        l.launch(Some(&self.window), gio::Cancellable::NONE, |_| {});
    }

    /// Canva gets a process of its own, so that closing this window does not end it.
    fn launch(self: &Rc<Self>) {
        use std::os::unix::process::CommandExt;
        let started = std::env::current_exe().and_then(|me| {
            Command::new(me).arg("run").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).process_group(0).spawn()
        });
        let mut child = match started {
            Ok(c) => c,
            Err(e) => return self.failed(&e.to_string()),
        };
        self.primary.set_sensitive(false);
        self.toast("Starting Canva…");
        let u = self.clone();
        glib::timeout_add_seconds_local_once(3, move || u.refresh());
        let u = self.clone();
        glib::spawn_future_local(async move {
            let ok = gio::spawn_blocking(move || child.wait().is_ok_and(|s| s.success())).await.unwrap_or(false);
            u.refresh();
            if !ok {
                let why = launcher::last(&u.paths).and_then(|l| l.finding).map(|f| format!("{}\n{}", f.kind, f.detail));
                u.failed(&why.unwrap_or_else(|| "Canva ended with an error. The log may say why.".into()));
            }
        });
    }

    fn refresh(self: &Rc<Self>) {
        self.show_program();
        let (u, p) = (self.clone(), self.paths.clone());
        glib::spawn_future_local(async move {
            let c = Config::load(&p);
            let result = gio::spawn_blocking(move || {
                let c = c.unwrap_or_default();
                (diagnostics::report(&p, &c), launcher::is_running(&p), runtime::list(&p).0.len() > 1)
            })
            .await;
            if let Ok((r, running, older)) = result {
                u.show(&r, running, older);
            }
        });
    }

    fn show(&self, r: &Report, running: bool, older_runtime: bool) {
        self.installed.set(r.installed.is_some());
        let container = r.runtime.as_ref().is_some_and(|s| s.container.running);
        match &r.installed {
            Some(i) => {
                // Canva's own icon, from the copy the user installed.
                match desktop::icon(&self.paths).and_then(|f| gtk::gdk::Texture::from_filename(f).ok()) {
                    Some(t) => self.hero.set_paintable(Some(&t)),
                    None => self.hero.set_icon_name(Some(APP_ID)),
                }
                self.hero.set_title(&format!("Canva {}", glib::markup_escape_text(&i.version)));
                self.hero.set_description(Some(if running { "Running" } else { "Installed" }));
                self.primary.set_label(if running { "Show Canva" } else { "Open Canva" });
            }
            None => {
                self.hero.set_icon_name(Some(APP_ID));
                self.hero.set_title("Canva is not installed");
                self.hero.set_description(Some("The current version is downloaded from Canva and checked."));
                self.primary.set_label("Install Canva");
            }
        }
        self.primary.set_sensitive(r.runtime.is_some());
        self.stop.set_visible(container);
        self.rows[0].set_subtitle(&match &r.runtime {
            Some(s) => s.version(),
            None => r.checks.first().map(|c| c.detail.clone()).unwrap_or_default(),
        });
        for (row, name) in [(1, "Graphics"), (2, "Web page sandbox")] {
            if let Some(c) = r.checks.iter().find(|c| c.name == name) {
                self.rows[row].set_subtitle(&capital(&c.detail));
            }
        }
        self.rows[3].set_subtitle(&match &r.last_launch {
            None => "Never".into(),
            Some(l) => {
                let end = match (&l.finding, l.running && running, l.exit_code) {
                    (_, true, _) => "running".into(),
                    _ if l.stopped => format!("stopped after {} s", l.seconds.unwrap_or(0)),
                    (Some(f), _, code) if code != Some(0) => format!("{}: {}", f.kind, f.detail),
                    (_, _, Some(0)) => format!("{} {} s", "ran for", l.seconds.unwrap_or(0)),
                    (_, _, Some(n)) => format!("{} {n}", "ended with error"),
                    _ => "ended unexpectedly".into(),
                };
                format!("{} · {end}", ago(l.started_at))
            }
        });
        let links = r.checks.iter().find(|c| c.name == "Sign-in links");
        self.rows[4].set_visible(links.is_some());
        if let Some(l) = links {
            self.rows[4].set_subtitle(if l.ok { "Return to Canva" } else { &l.detail });
        }
        let on = r.installed.is_some() && !container;
        self.installed_only.borrow().iter().for_each(|w| w.set_sensitive(on));
        if let Some(w) = &*self.rollback.borrow() {
            w.set_sensitive(on && r.installed.as_ref().is_some_and(|i| i.previous.is_some()));
        }
        if let Some(w) = &*self.runtime_rollback.borrow() {
            w.set_sensitive(older_runtime && !container);
        }
        self.host.set_subtitle(
            &[
                r.host.distribution.clone(),
                format!("Linux {}", r.host.kernel),
                r.host.cpu.clone(),
                r.host.gpus.join(", "),
                r.host.nvidia_driver.as_ref().map(|v| format!("NVIDIA {v}")).unwrap_or_default(),
                format!("{} GiB", (r.host.memory_mib + 512) / 1024),
            ]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" · "),
        );
        self.check_rows.take().iter().for_each(|w| self.checks.remove(w));
        for c in &r.checks {
            let w = row(c.name, &c.detail);
            let icon = gtk::Image::from_icon_name(if c.ok { "emblem-ok-symbolic" } else { "dialog-warning-symbolic" });
            icon.add_css_class(if c.ok { "success" } else { "warning" });
            icon.set_tooltip_text(Some(if c.ok { "OK" } else { "Needs attention" }));
            w.add_prefix(&icon);
            self.checks.add(&w);
            self.check_rows.borrow_mut().push(w);
        }
    }
}
