//! Repère ce qui occupe la mémoire pour rien, et nettoie.

use crate::{
    config::{Config, Rule},
    win,
};
use serde::Serialize;
use std::{
    collections::{HashMap, HashSet},
    path::Path,
    time::{Duration, Instant},
};

/// Un jeu en plein écran en occupe toujours plus ; une visionneuse, rarement.
const GAME_VRAM: u64 = 300 << 20;
/// En dessous, une application ne mérite pas d'être signalée.
const LEFTOVER_MIN: u64 = 30 << 20;
/// Sous 1 % d'un cœur, une application est considérée inactive.
const IDLE_CPU: f64 = 0.01;
const IDLE_FOR: Duration = Duration::from_secs(60);
/// Moteurs partagés par plusieurs applications : les fermer casserait les autres.
const SHARED: [&str; 1] = ["msedgewebview2.exe"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pid {
    pub id: u32,
    pub created: i64,
}

#[derive(Clone, Debug)]
pub struct App {
    /// Chemin de l'exécutable en minuscules.
    pub key: String,
    pub name: String,
    pub pids: Vec<Pid>,
    pub ram: u64,
    pub vram: u64,
    pub has_window: bool,
    pub foreground: bool,
    pub shared: bool,
    pub idle: Option<Duration>,
    pub rule: Rule,
}

impl App {
    /// Un débris : aucune fenêtre, plus d'activité, et pourtant de la mémoire occupée.
    pub fn leftover(&self) -> bool {
        !self.has_window
            && !self.foreground
            && self.rule != Rule::Keep
            && self.ram + self.vram >= LEFTOVER_MIN
            && self.idle.is_some_and(|d| d >= IDLE_FOR)
    }

    /// Ce que le prochain nettoyage vise dans cette application.
    pub fn targeted(&self) -> bool {
        !self.foreground && (self.rule == Rule::Close || self.leftover())
    }
}

#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    pub ram: win::Ram,
    pub counters: win::Counters,
    pub apps: Vec<App>,
    /// Le jeu qui occupe tout l'écran, s'il y en a un.
    pub game: Option<String>,
}

impl Snapshot {
    pub fn ram_used(&self) -> u64 {
        self.ram.total.saturating_sub(self.ram.available)
    }
    pub fn ram_percent(&self) -> u32 {
        (self.ram_used() * 100 / self.ram.total.max(1)) as u32
    }
    /// (RAM, VRAM) occupées par les débris et les applications à fermer.
    pub fn rust(&self) -> (u64, u64) {
        self.apps.iter().filter(|a| a.targeted()).fold((0, 0), |s, a| {
            // Une application « Alléger » garde sa VRAM : seule la fermeture la rend.
            (s.0 + a.ram, s.1 + if a.rule == Rule::Close { a.vram } else { 0 })
        })
    }
}

struct Activity {
    cpu: HashMap<u32, (i64, i64)>,
    idle_since: Option<Instant>,
}

pub struct Watcher {
    sampler: win::Sampler,
    windows_dir: String,
    session: u32,
    own_key: String,
    /// Chemins par (pid, création) : les relire à chaque passage coûterait cher.
    paths: HashMap<(u32, i64), Option<String>>,
    names: HashMap<String, String>,
    activity: HashMap<String, Activity>,
    last: Option<Instant>,
}

impl Watcher {
    pub fn new() -> Self {
        Self {
            sampler: win::Sampler::new(),
            windows_dir: win::windows_dir(),
            session: win::own_session(),
            own_key: win::exe_path(std::process::id()).unwrap_or_default().to_lowercase(),
            paths: HashMap::new(),
            names: HashMap::new(),
            activity: HashMap::new(),
            last: None,
        }
    }

    pub fn snapshot(&mut self, config: &Config) -> Snapshot {
        let now = Instant::now();
        let elapsed = self.last.replace(now).map(|t| now - t);
        let counters = self.sampler.read();
        let foreground = win::foreground();
        let window_pids: HashSet<u32> = win::user_windows().into_iter().map(|(_, p)| p).collect();

        let processes: Vec<_> = win::processes().into_iter().filter(|p| p.session == self.session).collect();
        let alive: HashSet<_> = processes.iter().map(|p| (p.pid, p.created)).collect();
        self.paths.retain(|k, _| alive.contains(k));

        let mut apps: HashMap<String, App> = HashMap::new();
        let mut cpu: HashMap<String, HashMap<u32, (i64, i64)>> = HashMap::new();
        for p in &processes {
            let path = self.paths.entry((p.pid, p.created)).or_insert_with(|| win::exe_path(p.pid));
            // Sans chemin lisible, le processus est protégé : on n'y touche pas.
            let Some(path) = path else { continue };
            let key = path.to_lowercase();
            if key.starts_with(&self.windows_dir) || key.contains("\\common files\\microsoft shared\\") || key == self.own_key {
                continue;
            }
            let is_foreground = foreground.as_ref().is_some_and(|f| f.pid == p.pid);
            let app = apps.entry(key.clone()).or_insert_with(|| App {
                name: self.names.entry(key.clone()).or_insert_with(|| display_name(path)).clone(),
                shared: SHARED.contains(&file_name(&key)),
                rule: config.rule(&key),
                key: key.clone(),
                pids: Vec::new(),
                ram: 0,
                vram: 0,
                has_window: false,
                foreground: false,
                idle: None,
            });
            app.pids.push(Pid { id: p.pid, created: p.created });
            app.ram += p.ram;
            app.vram += counters.vram_by_pid.get(&p.pid).copied().unwrap_or(0);
            app.has_window |= window_pids.contains(&p.pid);
            app.foreground |= is_foreground;
            cpu.entry(key).or_default().insert(p.pid, (p.created, p.cpu));
        }

        share_windows(&mut apps);

        self.activity.retain(|k, _| apps.contains_key(k));
        for (key, times) in cpu {
            let app = apps.get_mut(&key).unwrap();
            if app.shared && app.rule == Rule::Close {
                app.rule = Rule::Trim;
            }
            let a = self.activity.entry(key).or_insert(Activity { cpu: HashMap::new(), idle_since: None });
            if let Some(dt) = elapsed.filter(|_| !a.cpu.is_empty()) {
                let spent: i64 = times
                    .iter()
                    .map(|(pid, (created, t))| match a.cpu.get(pid) {
                        Some((c, before)) if c == created => t - before,
                        _ => *t,
                    })
                    .sum();
                if spent as f64 / 1e7 > dt.as_secs_f64() * IDLE_CPU {
                    a.idle_since = None;
                } else {
                    a.idle_since.get_or_insert(now);
                }
            }
            a.cpu = times;
            app.idle = a.idle_since.map(|t| now - t);
        }

        let mut apps: Vec<_> = apps.into_values().collect();
        apps.sort_by(|a, b| {
            (b.targeted(), b.ram + b.vram).cmp(&(a.targeted(), a.ram + a.vram)).then_with(|| a.key.cmp(&b.key))
        });
        let game = apps
            .iter()
            .find(|a| a.foreground && a.vram >= GAME_VRAM && foreground.as_ref().is_some_and(|f| f.fullscreen))
            .map(|a| a.key.clone());
        Snapshot { ram: win::ram(), counters, apps, game }
    }
}

fn file_name(path: &str) -> &str {
    path.rsplit('\\').next().unwrap_or(path)
}

fn display_name(path: &str) -> String {
    win::file_description(path).unwrap_or_else(|| {
        Path::new(path).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| path.to_owned())
    })
}

/// Une application sans fenêtre n'est pas un débris si un autre programme du même
/// dossier d'installation en a une : `steam.exe` et sa fenêtre `steamwebhelper.exe`.
fn share_windows(apps: &mut HashMap<String, App>) {
    let open: Vec<String> = apps.values().filter(|a| a.has_window).map(|a| a.key.clone()).collect();
    for app in apps.values_mut().filter(|a| !a.has_window) {
        app.has_window = open.iter().any(|o| same_install(&app.key, o));
    }
}

fn same_install(a: &str, b: &str) -> bool {
    let dir = |p: &str| p.rsplit_once('\\').map(|(d, _)| format!("{d}\\")).unwrap_or_default();
    let (a, b) = (dir(a), dir(b));
    let (short, long) = if a.len() <= b.len() { (a, b) } else { (b, a) };
    // `c:\program files\` ou `c:\users\x\` sont trop généraux pour signifier quoi que ce soit.
    let generic = short.matches('\\').count() < 3 || short.ends_with("\\programs\\") || short.ends_with("\\downloads\\");
    long == short || !generic && long.starts_with(&short)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trigger {
    /// L'utilisateur a cliqué.
    Manual,
    /// Un jeu démarre ou le seuil est franchi : ne ferme aucune fenêtre ouverte.
    Auto,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Report {
    pub ram_available_before: u64,
    pub ram_available_after: u64,
    pub vram_used_before: u64,
    pub vram_used_after: u64,
    pub trimmed: usize,
    pub closed: Vec<String>,
    /// Applications qui ont demandé une confirmation, ou que Windows protège.
    pub still_open: Vec<String>,
    pub cache_purged: Option<bool>,
}

impl Report {
    pub fn ram_freed(&self) -> u64 {
        self.ram_available_after.saturating_sub(self.ram_available_before)
    }
    pub fn vram_freed(&self) -> u64 {
        self.vram_used_before.saturating_sub(self.vram_used_after)
    }
}

pub fn clean(watcher: &mut Watcher, config: &Config, trigger: Trigger) -> Report {
    let before = watcher.snapshot(config);
    let mut report = Report {
        ram_available_before: before.ram.available,
        vram_used_before: before.counters.vram_used,
        ..Default::default()
    };

    let (close, rest): (Vec<_>, Vec<_>) =
        before.apps.iter().filter(|a| !a.foreground && a.rule != Rule::Keep).partition(|a| {
            a.rule == Rule::Close && (trigger == Trigger::Manual || !a.has_window)
        });
    close_apps(&close, &mut report);
    for app in rest {
        let done = app.pids.iter().filter(|p| win::trim(p.id, p.created)).count();
        report.trimmed += (done > 0) as usize;
    }
    if config.purge_cache {
        report.cache_purged = Some(win::purge_cache());
    }

    // Le pilote graphique met un instant à rendre la VRAM des applications fermées.
    std::thread::sleep(Duration::from_millis(if report.closed.is_empty() { 200 } else { 900 }));
    report.ram_available_after = win::ram().available;
    report.vram_used_after = watcher.sampler.read().vram_used;
    report
}

/// Demande d'abord poliment. Ne force que ce qui n'a plus de fenêtre : une fenêtre
/// encore là attend sans doute « Enregistrer les modifications ? ».
fn close_apps(apps: &[&App], report: &mut Report) {
    if apps.is_empty() {
        return;
    }
    let owned_windows = |app: &App| -> Vec<_> {
        win::user_windows().into_iter().filter(|(_, pid)| app.pids.iter().any(|p| p.id == *pid)).collect()
    };
    let running = |app: &App| app.pids.iter().any(|p| win::is_running(p.id, p.created));
    let mut asked = false;
    for app in apps {
        for (h, _) in owned_windows(app) {
            win::ask_close(h);
            asked = true;
        }
    }
    if asked {
        let deadline = Instant::now() + Duration::from_secs(4);
        while Instant::now() < deadline && apps.iter().any(|a| !owned_windows(a).is_empty()) {
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    for app in apps {
        if owned_windows(app).is_empty() {
            for p in &app.pids {
                win::terminate(p.id, p.created);
            }
        }
    }
    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline && apps.iter().any(|a| owned_windows(a).is_empty() && running(a)) {
        std::thread::sleep(Duration::from_millis(50));
    }
    for app in apps {
        let list = if running(app) { &mut report.still_open } else { &mut report.closed };
        list.push(app.name.clone());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(rule: Rule, has_window: bool, idle: u64) -> App {
        App {
            key: "c:\\apps\\x\\x.exe".into(),
            name: "X".into(),
            pids: vec![],
            ram: 200 << 20,
            vram: 100 << 20,
            has_window,
            foreground: false,
            shared: false,
            idle: Some(Duration::from_secs(idle)),
            rule,
        }
    }

    #[test]
    fn leftovers_are_idle_and_windowless() {
        assert!(app(Rule::Trim, false, 90).leftover());
        assert!(!app(Rule::Trim, true, 90).leftover());
        assert!(!app(Rule::Trim, false, 10).leftover());
        assert!(!app(Rule::Keep, false, 90).leftover());
    }

    #[test]
    fn foreground_is_never_targeted() {
        let mut a = app(Rule::Close, true, 0);
        assert!(a.targeted());
        a.foreground = true;
        assert!(!a.targeted());
    }

    #[test]
    fn vram_only_counts_when_closing() {
        let s = |rule| Snapshot { apps: vec![app(rule, false, 90)], ..Default::default() }.rust();
        assert_eq!(s(Rule::Trim), (200 << 20, 0));
        assert_eq!(s(Rule::Close), (200 << 20, 100 << 20));
    }

    #[test]
    fn install_folders() {
        assert!(same_install("c:\\program files\\steam\\steam.exe", "c:\\program files\\steam\\bin\\cef\\helper.exe"));
        assert!(!same_install("c:\\program files\\a\\a.exe", "c:\\program files\\b\\b.exe"));
        assert!(!same_install("c:\\program files\\a.exe", "c:\\program files\\b\\b.exe"));
        assert!(!same_install("c:\\users\\me\\appdata\\local\\programs\\a.exe", "c:\\users\\me\\appdata\\local\\programs\\b\\b.exe"));
    }

    /// Ferme pour de vrai un programme lancé par le test, sans toucher au reste.
    #[test]
    fn closes_a_real_process() {
        let mut child = std::process::Command::new("ping").args(["-n", "60", "127.0.0.1"])
            .stdout(std::process::Stdio::null()).spawn().unwrap();
        let id = child.id();
        let created = win::processes().into_iter().find(|p| p.pid == id).unwrap().created;
        assert!(win::trim(id, created));
        assert!(!win::terminate(id, created + 1), "un pid réutilisé ne doit pas être fermé");
        let mut target = app(Rule::Close, false, 90);
        target.pids = vec![Pid { id, created }];
        let mut report = Report::default();
        close_apps(&[&target], &mut report);
        assert_eq!(report.closed, ["X"]);
        assert!(child.try_wait().unwrap().is_some());
    }
}
