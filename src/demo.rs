//! Données inventées pour les captures d'écran : `RUSTOFF_DEMO=light|dark`.
//! Absent des versions publiées.

use crate::{
    config::Rule,
    engine::{App, Pid, Report, Snapshot},
    win::{Counters, Ram},
};
use std::time::Duration;

const MB: u64 = 1 << 20;

pub fn snapshot(cleaned: bool) -> Snapshot {
    let app = |name: &str, ram: u64, vram: u64, window: bool, idle_min: u64, rule: Rule| App {
        key: name.to_lowercase(),
        name: name.into(),
        pids: vec![Pid { id: 0, created: 0 }],
        ram: ram * MB,
        vram: vram * MB,
        has_window: window,
        foreground: false,
        shared: false,
        idle: (idle_min > 0).then(|| Duration::from_secs(idle_min * 60)),
        rule,
    };
    let mut apps = vec![
        app("Lanceur de jeux", 1480, 620, false, 47, Rule::Close),
        app("Éditeur vidéo (rendu)", 2310, 1890, false, 132, Rule::Close),
        app("Messagerie", 540, 210, false, 18, Rule::Trim),
        app("Navigateur", 2870, 940, true, 0, Rule::Trim),
        app("Lecteur de musique", 390, 160, true, 0, Rule::Keep),
        app("Synchronisation de fichiers", 180, 0, false, 0, Rule::Trim),
        app("Pilote de souris", 140, 38, false, 0, Rule::Keep),
    ];
    if cleaned {
        apps.drain(..2);
        apps[0].ram = 60 * MB;
        apps[0].idle = None;
    }
    Snapshot {
        ram: Ram { total: 32600 * MB, available: if cleaned { 21400 * MB } else { 17100 * MB } },
        counters: Counters {
            cache: 6100 * MB,
            vram_used: if cleaned { 2180 * MB } else { 4690 * MB },
            vram_total: 12200 * MB,
            ..Default::default()
        },
        apps,
        game: None,
    }
}

pub fn report() -> Report {
    Report {
        ram_available_after: 4300 * MB,
        vram_used_before: 2510 * MB,
        closed: vec!["Lanceur de jeux".into(), "Éditeur vidéo (rendu)".into()],
        ..Default::default()
    }
}
