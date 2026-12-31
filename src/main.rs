#![windows_subsystem = "windows"]

mod config;
#[cfg(debug_assertions)]
mod demo;
mod engine;
mod plate;
mod update;
mod win;

use config::{Config, Rule};
use engine::{App, Report, Snapshot, Trigger, Watcher};
use plate::{Palette, Shares};
use slint::{
    CloseRequestResponse, Color, ComponentHandle, Image, Model, ModelRc, Rgba8Pixel, SharedPixelBuffer, SharedString,
    Timer, TimerMode, VecModel,
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{RecvTimeoutError, Sender, channel},
    },
    thread,
    time::{Duration, Instant},
};
use tray_icon::{
    Icon, MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent,
    menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem},
};

slint::include_modules!();

/// En dessous, annoncer un gain n'aurait pas de sens.
const WORTH_SHOWING: u64 = 10 << 20;
const AUTO_PAUSE: Duration = Duration::from_secs(300);

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let has = |a: &str| args.iter().any(|x| x == a);
    if has("--status") || has("--clean") {
        return command_line(has("--clean"), args.iter().skip_while(|a| *a != "--report").nth(1));
    }
    let Some(instance) = win::claim_instance(has("--relaunch")) else {
        return win::show_other_instance();
    };
    if let Err(e) = run(instance, has("--tray")) {
        eprintln!("Rustoff n'a pas pu démarrer : {e}");
        std::process::exit(1);
    }
}

/// `rustoff --status` et `rustoff --clean [--report fichier.json]`
fn command_line(clean: bool, report: Option<&String>) {
    unsafe {
        use windows::Win32::System::Console::*;
        let _ = AttachConsole(ATTACH_PARENT_PROCESS);
    }
    let config = Config::load();
    let mut watcher = Watcher::new();
    if clean {
        let r = engine::clean(&mut watcher, &config, Trigger::Manual);
        println!("{}", summary(&r));
        if let Some(path) = report {
            let done = serde_json::to_vec_pretty(&r).map_err(Into::into).and_then(|j| std::fs::write(path, j));
            if let Err(e) = done {
                eprintln!("Rapport non écrit : {e}");
            }
        }
        return;
    }
    let s = watcher.snapshot(&config);
    println!("RAM   {} / {} ({} de cache)", size(s.ram_used()), size(s.ram.total), size(s.counters.cache));
    println!("VRAM  {} / {}  {}", size(s.counters.vram_used), size(s.counters.vram_total), s.counters.gpu);
    if let Some(game) = &s.game {
        println!("Jeu en plein écran : {game}");
    }
    for a in s.apps.iter().take(20) {
        println!("{:>9} {:>9}  {}", size(a.ram), size(a.vram), a.name);
    }
}

// ------------------------------------------------------------------- Textes

/// 1 536 Mo → « 1,5 Go »
fn size(bytes: u64) -> String {
    let mb = bytes as f64 / (1u64 << 20) as f64;
    if mb >= 1000.0 { format!("{:.1} Go", mb / 1024.0).replace('.', ",") } else { format!("{mb:.0} Mo") }
}

fn status(app: &App) -> String {
    let base = if app.foreground {
        "Au premier plan".into()
    } else if app.has_window {
        "Ouverte".into()
    } else if app.leftover() {
        let minutes = app.idle.unwrap_or_default().as_secs() / 60;
        format!("Sans fenêtre, inactive depuis {minutes} min")
    } else {
        "En arrière-plan".to_owned()
    };
    if app.shared { format!("{base}, partagée entre plusieurs applications") } else { base }
}

fn summary(r: &Report) -> String {
    let mut freed = Vec::new();
    if r.ram_freed() >= 1 << 20 {
        freed.push(format!("{} de RAM", size(r.ram_freed())));
    }
    if r.vram_freed() >= 1 << 20 {
        freed.push(format!("{} de VRAM", size(r.vram_freed())));
    }
    let mut out = if freed.is_empty() {
        "Rien à récupérer pour l'instant.".to_owned()
    } else {
        format!("{} récupérés.", freed.join(" et "))
    };
    if !r.closed.is_empty() {
        out += &format!(" Fermé : {}.", r.closed.join(", "));
    }
    if !r.still_open.is_empty() {
        out += &format!(" Encore ouvert : {}. Regardez si une confirmation est demandée.", r.still_open.join(", "));
    }
    if r.cache_purged == Some(false) {
        out += " Cache non vidé : droits administrateur nécessaires.";
    }
    out
}

fn gauge(title: &str, used: u64, total: u64, rust: u64, detail: String) -> Gauge {
    Gauge {
        title: title.into(),
        value: size(used).into(),
        total: format!("sur {}", size(total)).into(),
        rust: format!("{} à décaper", size(rust)).into(),
        has_rust: rust >= WORTH_SHOWING,
        detail: detail.into(),
    }
}

fn shares(used: u64, total: u64, rust: u64, cache: u64) -> Shares {
    let t = total.max(1) as f32;
    let rust = rust.min(used);
    Shares { used: (used - rust) as f32 / t, rust: rust as f32 / t, cache: cache as f32 / t }
}

// ------------------------------------------------------- Travail en arrière-plan

enum Job {
    Refresh,
    Clean,
}

struct Shared {
    config: Mutex<Config>,
    visible: AtomicBool,
    gaming: AtomicBool,
    /// Tenu pendant un nettoyage : on n'installe rien au milieu.
    cleaning: Mutex<()>,
    update: Mutex<Option<update::Ready>>,
}

/// Observe la mémoire et nettoie, hors du thread de l'interface.
fn worker(shared: Arc<Shared>, jobs: std::sync::mpsc::Receiver<Job>, ui: slint::Weak<MainWindow>) {
    #[cfg(debug_assertions)]
    if std::env::var_os("RUSTOFF_DEMO").is_some() {
        post(&ui, |app, state| state.show(app, &demo::snapshot(false)));
        while let Ok(job) = jobs.recv() {
            if let Job::Clean = job {
                post(&ui, |app, state| {
                    state.sweep.set(Some(Instant::now()));
                    state.show(app, &demo::snapshot(true));
                    app.set_message(summary(&demo::report()).into());
                });
            }
        }
        return;
    }
    let mut watcher = Watcher::new();
    let mut last_game: Option<String> = None;
    let mut last_auto: Option<Instant> = None;
    loop {
        let config = shared.config.lock().unwrap().clone();
        let snapshot = watcher.snapshot(&config);

        shared.gaming.store(snapshot.game.is_some(), Ordering::Relaxed);
        // Un même jeu ne déclenche qu'un nettoyage, même après un Alt+Tab.
        let mut auto = false;
        if let Some(game) = &snapshot.game
            && last_game.as_ref() != Some(game)
        {
            auto = config.clean_on_game;
            last_game = Some(game.clone());
        }
        if last_game.as_ref().is_some_and(|g| !snapshot.apps.iter().any(|a| a.key == *g)) {
            last_game = None;
        }
        if config.clean_on_threshold
            && snapshot.ram_percent() >= config.threshold_percent
            && last_auto.is_none_or(|t| t.elapsed() > AUTO_PAUSE)
        {
            auto = true;
        }
        post(&ui, move |app, state| state.show(app, &snapshot));

        if auto {
            last_auto = Some(Instant::now());
            let _guard = shared.cleaning.lock().unwrap();
            run_clean(&mut watcher, &config, Trigger::Auto, &ui);
            continue;
        }
        let pause = Duration::from_secs(if shared.visible.load(Ordering::Relaxed) { 2 } else { 5 });
        match jobs.recv_timeout(pause) {
            Ok(Job::Clean) => {
                let config = shared.config.lock().unwrap().clone();
                let _guard = shared.cleaning.lock().unwrap();
                run_clean(&mut watcher, &config, Trigger::Manual, &ui);
            }
            Ok(Job::Refresh) | Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

/// Cherche une nouvelle version chaque jour, et l'installe quand personne ne regarde.
fn updater(shared: Arc<Shared>, ui: slint::Weak<MainWindow>) {
    const DAY: Duration = Duration::from_secs(24 * 3600);
    const RETRY: Duration = Duration::from_secs(3600);
    let mut wait = Duration::from_secs(15);
    let mut last = Instant::now();
    loop {
        thread::sleep(Duration::from_secs(5));
        if !shared.config.lock().unwrap().auto_update {
            continue;
        }
        if last.elapsed() >= wait && !shared.gaming.load(Ordering::Relaxed) {
            last = Instant::now();
            wait = DAY;
            match update::fetch() {
                Ok(Some(ready)) => {
                    let version = ready.version.clone();
                    *shared.update.lock().unwrap() = Some(ready);
                    post(&ui, move |app, _| app.set_update_version(version.into()));
                }
                Ok(None) => {}
                // Pas de réseau, ou GitHub indisponible : on réessaie plus tard, sans déranger.
                Err(_) => wait = RETRY,
            }
        }
        if !shared.visible.load(Ordering::Relaxed)
            && !shared.gaming.load(Ordering::Relaxed)
            && shared.update.lock().unwrap().as_ref().is_some_and(|u| !u.tried)
            && install_update(&shared, update::After::Tray)
        {
            let _ = slint::quit_event_loop();
            return;
        }
    }
}

/// Vrai si l'installateur est lancé : il faut alors quitter.
fn install_update(shared: &Shared, after: update::After) -> bool {
    let _guard = shared.cleaning.lock().unwrap();
    let mut slot = shared.update.lock().unwrap();
    let Some(ready) = slot.as_mut() else { return false };
    if update::install(ready, after).is_ok() {
        *slot = None;
        return true;
    }
    ready.tried = true;
    false
}

fn run_clean(watcher: &mut Watcher, config: &Config, trigger: Trigger, ui: &slint::Weak<MainWindow>) {
    post(ui, |app, state| {
        app.set_busy(true);
        state.sweep.set(Some(Instant::now()));
    });
    let report = engine::clean(watcher, config, trigger);
    post(ui, move |app, _| {
        app.set_busy(false);
        let text = summary(&report);
        app.set_message(if trigger == Trigger::Auto { format!("Nettoyage automatique. {text}") } else { text }.into());
    });
}

thread_local! {
    static STATE: RefCell<Option<Rc<UiState>>> = const { RefCell::new(None) };
}

fn post(ui: &slint::Weak<MainWindow>, f: impl FnOnce(&MainWindow, &UiState) + Send + 'static) {
    let _ = ui.upgrade_in_event_loop(move |app| {
        let state = STATE.with_borrow(|s| s.clone());
        if let Some(state) = state {
            f(&app, &state);
        }
    });
}

// --------------------------------------------------------------- Interface

#[derive(Clone, Copy, PartialEq)]
struct Drawn {
    size: (u32, u32),
    palette: Palette,
    shares: [Shares; 2],
    sweep: Option<f32>,
}

struct UiState {
    rows: Rc<VecModel<AppRow>>,
    target: Cell<[Shares; 2]>,
    current: Cell<[Shares; 2]>,
    sweep: Cell<Option<Instant>>,
    drawn: Cell<Option<Drawn>>,
}

impl UiState {
    fn show(&self, app: &MainWindow, s: &Snapshot) {
        let (rust_ram, rust_vram) = s.rust();
        let c = &s.counters;
        let cache = c.cache.min(s.ram.available);
        let detail = format!("{} de cache    {} libres", size(cache), size(s.ram.available - cache));
        app.set_ram(gauge("RAM", s.ram_used(), s.ram.total, rust_ram, detail));
        let mut detail = format!("{} libres", size(c.vram_total.saturating_sub(c.vram_used)));
        // Alléger ne rend pas la VRAM : on dit ce qu'une fermeture rendrait.
        let locked: u64 = s.apps.iter().filter(|a| a.leftover() && a.rule == Rule::Trim).map(|a| a.vram).sum();
        if locked >= WORTH_SHOWING {
            detail += &format!("    {} de plus en fermant les débris", size(locked));
        }
        app.set_vram(gauge("VRAM", c.vram_used, c.vram_total, rust_vram.min(c.vram_used), detail));
        self.target.set([
            shares(s.ram_used(), s.ram.total, rust_ram, cache),
            shares(c.vram_used, c.vram_total, rust_vram, 0),
        ]);

        let mut rows: Vec<AppRow> = s.apps.iter().map(row).collect();
        if app.get_list_hovered() {
            // Garde l'ordre affiché, les nouvelles applications vont à la fin.
            let order: Vec<SharedString> = self.rows.iter().map(|r| r.key).collect();
            rows.sort_by_key(|r| order.iter().position(|k| *k == r.key).unwrap_or(usize::MAX));
        }
        // Mise à jour ligne par ligne : la liste garde sa position de défilement.
        while self.rows.row_count() > rows.len() {
            self.rows.remove(self.rows.row_count() - 1);
        }
        for (i, r) in rows.into_iter().enumerate() {
            match self.rows.row_data(i) {
                None => self.rows.push(r),
                Some(old) if old != r => self.rows.set_row_data(i, r),
                _ => {}
            }
        }
    }

    /// Redessine les tôles, seulement si quelque chose a bougé.
    fn draw(&self, app: &MainWindow) {
        const SWEEP: f32 = 0.9;
        let sweep = self.sweep.get().map(|t| t.elapsed().as_secs_f32() / SWEEP);
        let mut shares = self.current.get();
        if let Some(t) = sweep
            && t >= 1.0
        {
            if app.get_busy() {
                // La brosse repasse tant que le nettoyage n'est pas fini.
                self.sweep.set(Some(Instant::now()));
            } else {
                self.sweep.set(None);
                shares.iter_mut().for_each(|s| s.rust = 0.0);
            }
        }
        if sweep.is_none() {
            for (s, t) in shares.iter_mut().zip(self.target.get()) {
                s.approach(t);
            }
        }
        self.current.set(shares);

        let scale = app.window().scale_factor();
        let px = |l: f32| (l * scale).round().clamp(1.0, 4096.0) as u32;
        let theme = app.global::<Theme>();
        let rgb = |c: Color| [c.red(), c.green(), c.blue()];
        let next = Drawn {
            size: (px(app.get_plate_width()), px(app.get_plate_height())),
            palette: Palette {
                used: rgb(theme.get_plate_used()),
                rust: rgb(theme.get_plate_rust()),
                cache: rgb(theme.get_plate_cache()),
                free: rgb(theme.get_plate_free()),
            },
            shares,
            sweep: sweep.map(|t| t.min(1.0)),
        };
        if self.drawn.replace(Some(next)) == Some(next) {
            return;
        }
        let image = |s: Shares| {
            let (w, h) = next.size;
            let pixels = plate::render(w, h, scale, s, next.palette, next.sweep);
            let mut buf = SharedPixelBuffer::<Rgba8Pixel>::new(w, h);
            for (to, [r, g, b, a]) in buf.make_mut_slice().iter_mut().zip(pixels) {
                *to = Rgba8Pixel { r, g, b, a };
            }
            Image::from_rgba8(buf)
        };
        app.set_ram_plate(image(shares[0]));
        app.set_vram_plate(image(shares[1]));
    }
}

fn row(a: &App) -> AppRow {
    AppRow {
        key: a.key.as_str().into(),
        name: a.name.as_str().into(),
        status: status(a).into(),
        ram: size(a.ram).into(),
        vram: if a.vram >= 1 << 20 { size(a.vram) } else { "–".into() }.into(),
        leftover: a.leftover(),
        can_close: !a.shared,
        rule: a.rule.index(),
    }
}

fn run(instance: win::Owned, start_hidden: bool) -> Result<(), Box<dyn std::error::Error>> {
    let config = Config::load();
    let app = MainWindow::new()?;
    app.set_version(env!("CARGO_PKG_VERSION").into());
    app.set_elevated(win::is_elevated());
    app.set_autostart(win::autostart());
    app.set_clean_on_game(config.clean_on_game);
    app.set_clean_on_threshold(config.clean_on_threshold);
    app.set_threshold(config.threshold_percent as i32);
    app.set_purge_cache(config.purge_cache);
    app.set_close_to_tray(config.close_to_tray);
    app.set_auto_update(config.auto_update);
    app.set_message(if update::just_updated() {
        format!("Rustoff a été mis à jour : version {}.", update::CURRENT).into()
    } else {
        "Choisissez quoi faire de chaque application, puis nettoyez.".into()
    });

    #[cfg(debug_assertions)]
    if let Ok(theme) = std::env::var("RUSTOFF_DEMO") {
        app.global::<Theme>().set_dark(theme == "dark");
    }

    let rows = Rc::new(VecModel::default());
    app.set_apps(ModelRc::from(rows.clone()));
    let state = Rc::new(UiState {
        rows,
        target: Default::default(),
        current: Default::default(),
        sweep: Default::default(),
        drawn: Default::default(),
    });
    STATE.set(Some(state.clone()));

    let shared = Arc::new(Shared { config: Mutex::new(config), visible: AtomicBool::new(!start_hidden),
        gaming: AtomicBool::new(false),
        cleaning: Mutex::new(()),
        update: Mutex::new(None),
    });
    if update::supported() {
        app.set_update_supported(true);
        let (shared, ui) = (shared.clone(), app.as_weak());
        thread::spawn(move || updater(shared, ui));
    }
    let (jobs, inbox) = channel();
    thread::spawn({
        let (shared, ui) = (shared.clone(), app.as_weak());
        move || worker(shared, inbox, ui)
    });

    let draw = Rc::new(Timer::default());
    let start_drawing = {
        let (draw, state, ui) = (draw.clone(), state.clone(), app.as_weak());
        move || {
            let (state, ui) = (state.clone(), ui.clone());
            draw.start(TimerMode::Repeated, Duration::from_millis(33), move || {
                if let Some(app) = ui.upgrade() {
                    state.draw(&app);
                }
            });
        }
    };

    let show = {
        let (ui, shared, jobs, start_drawing) = (app.as_weak(), shared.clone(), jobs.clone(), start_drawing.clone());
        Rc::new(move || {
            if let Some(app) = ui.upgrade() {
                shared.visible.store(true, Ordering::Relaxed);
                let _ = app.show();
                app.window().set_minimized(false);
                start_drawing();
                let _ = jobs.send(Job::Refresh);
            }
        })
    };

    connect(&app, &shared, &jobs);
    app.window().on_close_requested({
        let (shared, draw) = (shared.clone(), draw.clone());
        move || {
            if shared.config.lock().unwrap().close_to_tray {
                shared.visible.store(false, Ordering::Relaxed);
                draw.stop();
            } else {
                let _ = slint::quit_event_loop();
            }
            CloseRequestResponse::HideWindow
        }
    });

    // L'icône doit naître sur ce thread et vivre aussi longtemps que la boucle.
    let _tray = tray(&jobs, show.clone())?;

    thread::spawn({
        let ui = app.as_weak();
        move || {
            while win::wait_show_request(&instance) {
                let _ = ui.upgrade_in_event_loop(|_| SHOW.with_borrow(|s| s.iter().for_each(|f| f())));
            }
        }
    });

    if !start_hidden {
        show();
    }
    slint::run_event_loop_until_quit()?;
    // On quitte : c'est le bon moment pour installer une version déjà prête.
    let ready = shared.update.lock().unwrap().as_ref().is_some_and(|u| !u.tried);
    if ready && shared.config.lock().unwrap().auto_update {
        install_update(&shared, update::After::Quit);
    }
    Ok(())
}

thread_local! {
    static SHOW: RefCell<Option<Rc<dyn Fn()>>> = const { RefCell::new(None) };
}

fn connect(app: &MainWindow, shared: &Arc<Shared>, jobs: &Sender<Job>) {
    app.on_clean({
        let jobs = jobs.clone();
        move || {
            let _ = jobs.send(Job::Clean);
        }
    });
    app.on_set_rule({
        let (shared, jobs, ui) = (shared.clone(), jobs.clone(), app.as_weak());
        move |key, rule| {
            shared.config.lock().unwrap().set_rule(&key, Rule::from_index(rule));
            save(&shared, &ui);
            let _ = jobs.send(Job::Refresh);
        }
    });
    app.on_settings_changed({
        let (shared, ui) = (shared.clone(), app.as_weak());
        move || {
            let Some(app) = ui.upgrade() else { return };
            {
                let mut c = shared.config.lock().unwrap();
                c.clean_on_game = app.get_clean_on_game();
                c.clean_on_threshold = app.get_clean_on_threshold();
                c.threshold_percent = app.get_threshold() as u32;
                c.purge_cache = app.get_purge_cache();
                c.close_to_tray = app.get_close_to_tray();
                c.auto_update = app.get_auto_update();
            }
            save(&shared, &ui);
        }
    });
    app.on_autostart_changed({
        let ui = app.as_weak();
        move |on| {
            win::set_autostart(on);
            if let Some(app) = ui.upgrade() {
                // Affiche ce que Windows a vraiment retenu.
                app.set_autostart(win::autostart());
            }
        }
    });
    app.on_install_update({
        let (shared, ui) = (shared.clone(), app.as_weak());
        move || {
            if install_update(&shared, update::After::Show) {
                let _ = slint::quit_event_loop();
            } else if let Some(app) = ui.upgrade() {
                app.set_message("La mise à jour n'a pas pu démarrer.".into());
            }
        }
    });
    let shared = shared.clone();
    app.on_elevate(move || {
        if win::relaunch_elevated() {
            // La copie administrateur prend le relais : ne rien remplacer sous elle.
            *shared.update.lock().unwrap() = None;
            let _ = slint::quit_event_loop();
        }
    });
}

fn save(shared: &Shared, ui: &slint::Weak<MainWindow>) {
    if let Err(e) = shared.config.lock().unwrap().save()
        && let Some(app) = ui.upgrade()
    {
        app.set_message(format!("Réglages non enregistrés : {e}").into());
    }
}

fn tray(jobs: &Sender<Job>, show: Rc<dyn Fn()>) -> Result<tray_icon::TrayIcon, Box<dyn std::error::Error>> {
    let menu = Menu::new();
    let open = MenuItem::new("Ouvrir Rustoff", true, None);
    let clean = MenuItem::new("Nettoyer maintenant", true, None);
    let quit = MenuItem::new("Quitter", true, None);
    menu.append_items(&[&open, &clean, &PredefinedMenuItem::separator(), &quit])?;
    SHOW.set(Some(show));

    let run_show = || {
        let _ = slint::invoke_from_event_loop(|| SHOW.with_borrow(|s| s.iter().for_each(|f| f())));
    };
    MenuEvent::set_event_handler(Some(Arc::new({
        let (open, clean, quit, jobs) = (open.id().clone(), clean.id().clone(), quit.id().clone(), jobs.clone());
        move |e: MenuEvent| {
            if e.id == open {
                run_show();
            } else if e.id == clean {
                let _ = jobs.send(Job::Clean);
            } else if e.id == quit {
                let _ = slint::quit_event_loop();
            }
        }
    })));
    TrayIconEvent::set_event_handler(Some(move |e| {
        if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = e {
            run_show();
        }
    }));
    Ok(TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_menu_on_left_click(false)
        .with_tooltip("Rustoff")
        .with_icon(Icon::from_resource(1, None)?)
        .build()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_read_in_french() {
        assert_eq!(size(512 << 20), "512 Mo");
        assert_eq!(size(1536 << 20), "1,5 Go");
    }

    #[test]
    fn summary_reports_only_what_was_measured() {
        let mut r = Report { ram_available_before: 100 << 20, ram_available_after: 612 << 20, ..Default::default() };
        assert_eq!(summary(&r), "512 Mo de RAM récupérés.");
        r.ram_available_after = 0;
        assert_eq!(summary(&r), "Rien à récupérer pour l'instant.");
    }
}
