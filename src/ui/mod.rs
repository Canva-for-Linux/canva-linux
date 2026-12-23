//! The manager window.
use adw::prelude::*;
use anyhow::Result;
use canva_linux::config::{Config, Display, Gpu};
use canva_linux::diagnostics::{self, Report};
use canva_linux::paths::{Lock, Paths};
use canva_linux::runtime::{self, Runtime};
use canva_linux::{desktop, installer, launcher, prefix, redact, APP_ID};
use gtk::{gio, glib};
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::rc::Rc;
use std::sync::LazyLock;

static ITALIAN: LazyLock<bool> = LazyLock::new(|| {
    let v = ["LC_ALL", "LC_MESSAGES", "LANG"].iter().find_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty()));
    v.is_some_and(|v| v.starts_with("it"))
});

/// English or Italian, by the locale.
fn tr(en: &'static str, it: &'static str) -> &'static str {
    if *ITALIAN {
        it
    } else {
        en
    }
}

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
    rows: [adw::ActionRow; 4],
    installed_only: RefCell<Vec<gtk::Widget>>,
    rollback: RefCell<Option<gtk::Widget>>,
    runtime_rollback: RefCell<Option<gtk::Widget>>,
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
    if app.run_with_args::<&str>(&[]) == glib::ExitCode::SUCCESS {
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

fn ago(t: u64) -> String {
    glib::DateTime::from_unix_local(t as i64).and_then(|d| d.format("%x %H:%M")).map(Into::into).unwrap_or_default()
}

impl Ui {
    fn build(app: &adw::Application, paths: Paths) {
        let stack = adw::ViewStack::new();
        let primary = gtk::Button::builder().css_classes(["suggested-action", "pill"]).halign(gtk::Align::Center).build();
        let stop = gtk::Button::builder().label(tr("Stop Darling", "Ferma Darling")).css_classes(["pill"]).visible(false).build();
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
                row(tr("Graphics", "Grafica"), "…"),
                row(tr("Last launch", "Ultimo avvio"), "…"),
                row(tr("Sign-in links", "Link di accesso"), "…"),
            ],
            installed_only: Default::default(),
            rollback: Default::default(),
            runtime_rollback: Default::default(),
            checks: adw::PreferencesGroup::builder().title(tr("Checks", "Verifiche")).build(),
            check_rows: Default::default(),
            host: row(tr("This computer", "Questo computer"), "…"),
            installed: Cell::new(false),
            working: Cell::new(false),
            stack,
            paths,
        });
        ui.pages();
        let u = ui.clone();
        ui.primary.connect_clicked(move |_| if u.installed.get() { u.launch() } else { u.choose_image() });
        let u = ui.clone();
        ui.stop.connect_clicked(move |_| {
            u.ask(
                tr("Stop Darling?", "Fermare Darling?"),
                tr(
                    "Canva closes at once. Changes it has not saved are lost.",
                    "Canva si chiude subito. Le modifiche non salvate vanno perse.",
                ),
                tr("Stop", "Ferma"),
                |u| {
                    u.task(|p, c, _| {
                        Runtime::find(p, c)?.shutdown()?;
                        Ok(String::new())
                    })
                },
            );
        });
        ui.window.present();
        ui.refresh();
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
        self.page("home", "Canva", "go-home-symbolic", &[&top, &group(tr("Status", "Stato"), &self.rows.iter().collect::<Vec<_>>())]);

        let choose = tr("Choose…", "Scegli…");
        let install = self.action(
            tr("Install or update", "Installa o aggiorna"),
            tr("From the macOS disk image (.dmg) that Canva offers", "Dall'immagine disco (.dmg) per macOS fornita da Canva"),
            choose,
            None,
            |u| u.choose_image(),
        );
        let repair = self.action(
            tr("Repair", "Ripara"),
            tr("Verifies every file and restores the menu entry", "Verifica ogni file e ripristina la voce di menu"),
            tr("Repair", "Ripara"),
            None,
            |u| u.task(|p, _, _| Ok(format!("{} {}", installer::repair(p)?, tr("files are intact", "file sono intatti")))),
        );
        let back = self.action(
            tr("Earlier version", "Versione precedente"),
            tr("The one that was replaced last", "Quella sostituita per ultima"),
            tr("Go back", "Torna"),
            None,
            |u| u.task(|p, c, _| Ok(format!("Canva {}", installer::rollback(p, c)?.version))),
        );
        let folder = self.action(
            tr("Files", "File"),
            tr("Installation and log folders", "Cartelle di installazione e dei log"),
            tr("Open", "Apri"),
            None,
            |u| u.show_folder(&u.paths.data),
        );
        let logs = self.action(
            "Log",
            tr("Credentials are removed before anything is written", "Le credenziali vengono rimosse prima della scrittura"),
            tr("Open", "Apri"),
            None,
            |u| u.show_folder(&u.paths.logs()),
        );
        let remove = self.action(
            tr("Uninstall", "Disinstalla"),
            tr("Your sign-in and local data are kept", "L'accesso e i dati locali vengono conservati"),
            tr("Uninstall", "Disinstalla"),
            Some("destructive-action"),
            |u| {
                u.ask(
                    tr("Uninstall Canva?", "Disinstallare Canva?"),
                    tr(
                        "The prefix with your sign-in stays, and is used again if you reinstall.",
                        "Il prefisso con il tuo accesso resta e verrà riutilizzato se reinstalli.",
                    ),
                    tr("Uninstall", "Disinstalla"),
                    |u| {
                        u.task(|p, c, _| {
                            installer::uninstall(p, c, false)?;
                            Ok(tr("Canva was removed", "Canva è stato rimosso").into())
                        })
                    },
                )
            },
        );
        let backup = self.action(
            "Backup",
            tr("Contains your signed-in session: keep it private", "Contiene la tua sessione: tienilo privato"),
            tr("Create", "Crea"),
            None,
            |u| {
                u.task(|p, c, _| {
                    Ok(format!(
                        "{} {}",
                        tr("Saved:", "Salvato:"),
                        prefix::backup(p, &Runtime::find(p, c)?)?.file_name().unwrap_or_default().to_string_lossy()
                    ))
                })
            },
        );
        let restore = self.action(
            tr("Restore", "Ripristina"),
            tr("The present prefix is moved aside, not deleted", "Il prefisso attuale viene spostato, non eliminato"),
            choose,
            None,
            |u| {
                let start = u.paths.backups();
                u.choose_file(tr("Backup", "Backup"), "*.tar.zst", Some(start), |u, f| {
                    u.task(move |p, c, _| {
                        prefix::restore(p, &Runtime::find(p, c)?, &f)?;
                        Ok(tr("The prefix was restored", "Il prefisso è stato ripristinato").into())
                    })
                });
            },
        );
        let add = self.action(
            tr("Add a Darling build", "Aggiungi una build di Darling"),
            tr("A tar archive with bin/darling", "Un archivio tar con bin/darling"),
            choose,
            None,
            |u| {
                u.choose_file("Darling", "*.tar*", None, |u, f| {
                    u.task(move |p, c, say| {
                        let stem = f.file_name().and_then(|n| n.to_str()).and_then(|n| n.split(".tar").next()).unwrap_or("darling");
                        let name: String =
                            stem.chars().map(|c| if c.is_ascii_alphanumeric() || "._-".contains(c) { c } else { '-' }).collect();
                        let _lock = Lock::acquire(p)?;
                        if let Ok(r) = Runtime::find(p, c) {
                            r.require_stopped()?;
                        }
                        say(tr("Unpacking", "Estrazione"));
                        runtime::add(p, &f, &name)?;
                        Ok(format!("{} {name}", tr("Using", "In uso:")))
                    })
                })
            },
        );
        let old = self.action(
            tr("Earlier Darling build", "Build di Darling precedente"),
            tr("If the present one does not work", "Se quella attuale non funziona"),
            tr("Go back", "Torna"),
            None,
            |u| {
                u.task(|p, c, _| {
                    let _lock = Lock::acquire(p)?;
                    Runtime::find(p, c)?.require_stopped()?;
                    Ok(format!("{} {}", tr("Using", "In uso:"), runtime::rollback(p)?))
                })
            },
        );
        *self.installed_only.borrow_mut() = [&repair, &remove, &backup].map(|r| r.clone().upcast()).into();
        *self.rollback.borrow_mut() = Some(back.clone().upcast());
        *self.runtime_rollback.borrow_mut() = Some(old.clone().upcast());
        self.page(
            "manage",
            tr("Manage", "Gestione"),
            "applications-system-symbolic",
            &[
                &group("Canva", &[&install, &repair, &back, &folder, &logs, &remove]),
                &group(tr("Data", "Dati"), &[&backup, &restore]),
                &group("Darling", &[&add, &old]),
            ],
        );
        self.settings();

        let copy = self.action(
            tr("Report", "Resoconto"),
            tr("Without credentials, for a bug report", "Senza credenziali, per una segnalazione"),
            tr("Copy", "Copia"),
            None,
            |u| {
                let (p, u) = (u.paths.clone(), u.clone());
                glib::spawn_future_local(async move {
                    let text = gio::spawn_blocking(move || diagnostics::report_json(&p, &Config::load(&p).unwrap_or_default()))
                        .await
                        .unwrap_or_default();
                    u.window.clipboard().set_text(&text);
                    u.toast(tr("Copied", "Copiato"));
                });
            },
        );
        self.page(
            "diagnostics",
            tr("Diagnostics", "Diagnostica"),
            "system-search-symbolic",
            &[&group(tr("System", "Sistema"), &[&self.host, &copy]), &self.checks],
        );

        let header = adw::HeaderBar::builder()
            .title_widget(&adw::ViewSwitcher::builder().stack(&self.stack).policy(adw::ViewSwitcherPolicy::Wide).build())
            .build();
        let about = gtk::Button::builder().icon_name("help-about-symbolic").tooltip_text(tr("About", "Informazioni")).build();
        let w = self.window.clone();
        about.connect_clicked(move |_| adw::AboutDialog::builder()
            .application_name("Canva for Linux").application_icon(APP_ID).version(env!("CARGO_PKG_VERSION")).license_type(gtk::License::Gpl30)
            .website("https://github.com/Canva-for-Linux/canva-linux")
            .comments(tr("Unofficial. Not made, endorsed or supported by Canva or Apple. It runs your own copy of the macOS app through Darling.",
                "Non ufficiale. Non realizzato, approvato o supportato da Canva o Apple. Esegue la tua copia dell'app macOS tramite Darling."))
            .build().present(Some(&w)));
        header.pack_end(&about);
        let view = adw::ToolbarView::new();
        view.add_top_bar(&header);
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
        let auto = tr("Automatic", "Automatico");
        let display = combo(
            tr("Display", "Sessione grafica"),
            tr("Automatic uses Wayland when the session has it", "Automatico usa Wayland se disponibile"),
            &[auto, "Wayland", "X11"],
            now.display as usize,
        );
        let gpu = combo(
            tr("Graphics", "Grafica"),
            tr("Software is slower, and helps when the window stays empty", "Software è più lento, ma aiuta se la finestra resta vuota"),
            &[auto, "Software"],
            now.gpu as usize,
        );
        let scales = [None, Some(1.0), Some(1.25), Some(1.5), Some(1.75), Some(2.0)];
        let scale = combo(
            tr("Scale", "Scala"),
            "",
            &[auto, "100 %", "125 %", "150 %", "175 %", "200 %"],
            scales.iter().position(|s| *s == now.scale).unwrap_or(0),
        );
        let missing = adw::SwitchRow::builder()
            .title(tr("List missing macOS functions", "Elenca le funzioni macOS mancanti"))
            .subtitle(tr("For developers; slows the start", "Per sviluppatori; rallenta l'avvio"))
            .active(now.collect_missing_symbols)
            .build();
        let change = |f: Box<dyn Fn(&mut Config)>| {
            let u = self.clone();
            move || {
                let saved = Config::load(&u.paths).and_then(|mut c| {
                    f(&mut c);
                    c.save(&u.paths)
                });
                match saved {
                    Ok(()) => u.toast(tr("Used from the next start of Canva", "Valido dal prossimo avvio di Canva")),
                    Err(e) => u.failed(&format!("{e:#}")),
                }
            }
        };
        let r = display.clone();
        let f = change(Box::new(move |c| c.display = [Display::Auto, Display::Wayland, Display::X11][r.selected().min(2) as usize]));
        display.connect_selected_notify(move |_| f());
        let r = gpu.clone();
        let f = change(Box::new(move |c| c.gpu = [Gpu::Auto, Gpu::Software][r.selected().min(1) as usize]));
        gpu.connect_selected_notify(move |_| f());
        let r = scale.clone();
        let f = change(Box::new(move |c| c.scale = scales[r.selected().min(5) as usize]));
        scale.connect_selected_notify(move |_| f());
        let r = missing.clone();
        let f = change(Box::new(move |c| c.collect_missing_symbols = r.is_active()));
        missing.connect_active_notify(move |_| f());
        let g = adw::PreferencesGroup::builder().title(tr("Launch", "Avvio")).build();
        g.add(&display);
        g.add(&gpu);
        g.add(&scale);
        let d = adw::PreferencesGroup::builder().title(tr("Diagnosis", "Diagnosi")).build();
        d.add(&missing);
        self.page("settings", tr("Settings", "Impostazioni"), "preferences-system-symbolic", &[&g, &d]);
    }

    fn toast(&self, text: &str) {
        if !text.is_empty() {
            self.toasts.add_toast(adw::Toast::builder().title(glib::markup_escape_text(text)).build());
        }
    }

    fn failed(&self, text: &str) {
        let d = adw::AlertDialog::new(Some(tr("That did not work", "Operazione non riuscita")), Some(&redact::redact(text)));
        d.add_response("ok", tr("Close", "Chiudi"));
        d.present(Some(&self.window));
    }

    fn ask(self: &Rc<Self>, title: &str, body: &str, yes: &str, f: impl Fn(&Rc<Self>) + 'static) {
        let d = adw::AlertDialog::new(Some(title), Some(body));
        d.add_responses(&[("no", tr("Cancel", "Annulla")), ("yes", yes)]);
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
        self.busy_label.set_text(tr("Working…", "Un momento…"));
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
                Err(_) => u.failed(tr("The operation ended unexpectedly.", "L'operazione si è interrotta.")),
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

    fn choose_image(self: &Rc<Self>) {
        self.choose_file(tr("macOS disk image", "Immagine disco macOS"), "*.dmg", None, |u, f| {
            u.task(move |p, c, say| {
                Ok(format!("{} Canva {}", tr("Installed", "Installato"), installer::install(p, c, &f, &|m| say(progress(m)))?.version))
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
        self.toast(tr("Starting Canva…", "Avvio di Canva…"));
        let u = self.clone();
        glib::timeout_add_seconds_local_once(3, move || u.refresh());
        let u = self.clone();
        glib::spawn_future_local(async move {
            let ok = gio::spawn_blocking(move || child.wait().is_ok_and(|s| s.success())).await.unwrap_or(false);
            u.refresh();
            if !ok {
                let why = launcher::last(&u.paths).and_then(|l| l.finding).map(|f| format!("{}\n{}", f.kind, f.detail));
                u.failed(&why.unwrap_or_else(|| {
                    tr(
                        "Canva ended with an error. The log may say why.",
                        "Canva è terminato con un errore. Il log può spiegarne il motivo.",
                    )
                    .into()
                }));
            }
        });
    }

    fn refresh(self: &Rc<Self>) {
        let (u, p) = (self.clone(), self.paths.clone());
        glib::spawn_future_local(async move {
            let c = Config::load(&p);
            let result = gio::spawn_blocking(move || {
                let c = c.unwrap_or_default();
                (diagnostics::report(&p, &c), launcher::is_running(&p), c.gpu, runtime::list(&p).0.len() > 1)
            })
            .await;
            if let Ok((r, running, gpu, older)) = result {
                u.show(&r, running, gpu, older);
            }
        });
    }

    fn show(&self, r: &Report, running: bool, gpu: Gpu, older_runtime: bool) {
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
                self.hero.set_description(Some(if running { tr("Running", "In esecuzione") } else { tr("Installed", "Installato") }));
                self.primary.set_label(if running { tr("Show Canva", "Mostra Canva") } else { tr("Open Canva", "Apri Canva") });
            }
            None => {
                self.hero.set_icon_name(Some(APP_ID));
                self.hero.set_title(tr("Canva is not installed", "Canva non è installato"));
                self.hero.set_description(Some(tr(
                    "Choose the macOS disk image you downloaded from canva.com.",
                    "Scegli l'immagine disco per macOS scaricata da canva.com.",
                )));
                self.primary.set_label(tr("Choose disk image…", "Scegli immagine disco…"));
            }
        }
        self.primary.set_sensitive(r.runtime.is_some());
        self.stop.set_visible(container);
        self.rows[0].set_subtitle(&match &r.runtime {
            Some(s) => s.version(),
            None => r.checks.first().map(|c| c.detail.clone()).unwrap_or_default(),
        });
        let drivers =
            if r.host.vulkan_drivers.is_empty() { tr("no Vulkan driver", "nessun driver Vulkan").into() } else { r.host.gpus.join(", ") };
        let choice = if gpu == Gpu::Software { tr("Software", "Software") } else { tr("Automatic", "Automatica") };
        self.rows[1].set_subtitle(&if drivers.is_empty() { choice.into() } else { format!("{choice} · {drivers}") });
        self.rows[2].set_subtitle(&match &r.last_launch {
            None => tr("Never", "Mai").into(),
            Some(l) => {
                let end = match (&l.finding, l.running && running, l.exit_code) {
                    (_, true, _) => tr("running", "in esecuzione").into(),
                    (Some(f), _, code) if code != Some(0) => format!("{}: {}", f.kind, f.detail),
                    (_, _, Some(0)) => format!("{} {} s", tr("ran for", "durata"), l.seconds.unwrap_or(0)),
                    (_, _, Some(n)) => format!("{} {n}", tr("ended with error", "terminato con errore")),
                    _ => tr("ended unexpectedly", "terminato in modo inatteso").into(),
                };
                format!("{} · {end}", ago(l.started_at))
            }
        });
        let links = r.checks.iter().find(|c| c.name == "Sign-in links");
        self.rows[3].set_visible(links.is_some());
        if let Some(l) = links {
            self.rows[3].set_subtitle(if l.ok { tr("Return to Canva", "Tornano a Canva") } else { &l.detail });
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
            let w = row(check_name(c.name), &c.detail);
            let icon = gtk::Image::from_icon_name(if c.ok { "emblem-ok-symbolic" } else { "dialog-warning-symbolic" });
            icon.add_css_class(if c.ok { "success" } else { "warning" });
            icon.set_tooltip_text(Some(if c.ok { "OK" } else { tr("Needs attention", "Da controllare") }));
            w.add_prefix(&icon);
            self.checks.add(&w);
            self.check_rows.borrow_mut().push(w);
        }
    }
}

fn progress(m: &str) -> &str {
    match m {
        "Checking the disk image" => tr("Checking the disk image", "Controllo dell'immagine disco"),
        "Unpacking" => tr("Unpacking", "Estrazione"),
        "Verifying the application" => tr("Verifying the application", "Verifica dell'applicazione"),
        "Preparing the Darling prefix" => tr("Preparing the Darling prefix", "Preparazione del prefisso Darling"),
        "Installing" => tr("Installing", "Installazione"),
        "Adding Canva to the applications menu" => tr("Adding Canva to the applications menu", "Aggiunta di Canva al menu"),
        other => other,
    }
}

fn check_name(name: &'static str) -> &'static str {
    match name {
        "Container mode" => tr(name, "Modalità del container"),
        "System image" => tr(name, "Immagine di sistema"),
        "Darling warning" => tr(name, "Avviso di Darling"),
        "Display" => tr(name, "Sessione grafica"),
        "Vulkan drivers" => tr(name, "Driver Vulkan"),
        "Sign-in links" => tr(name, "Link di accesso"),
        other => other,
    }
}
