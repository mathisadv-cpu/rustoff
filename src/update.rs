//! Mise à jour automatique depuis les versions publiées sur GitHub.

use crate::win;
use serde::Deserialize;
use std::{env, fs, io::Write, path::PathBuf, process::Command};

const LATEST: (&str, &str) = ("api.github.com", "/repos/mathisadv-cpu/rustoff/releases/latest");
const DOWNLOADS: &str = "https://github.com/mathisadv-cpu/rustoff/releases/download/";
const INSTALLER: &str = "Rustoff-setup.exe";
pub const CURRENT: &str = env!("CARGO_PKG_VERSION");

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
    /// « sha256:… », calculé par GitHub.
    digest: Option<String>,
}

#[derive(Clone, Debug)]
pub struct Ready {
    pub version: String,
    installer: PathBuf,
    /// Cette version a déjà été tentée sans succès : ne plus insister seul.
    pub tried: bool,
}

fn parse(version: &str) -> Option<[u32; 3]> {
    let mut parts = version.trim_start_matches('v').split('.').map(|p| p.parse().ok());
    let v = [parts.next()??, parts.next()??, parts.next()??];
    parts.next().is_none().then_some(v)
}

fn newer(candidate: &str, current: &str) -> bool {
    matches!((parse(candidate), parse(current)), (Some(a), Some(b)) if a > b)
}

fn folder() -> Option<PathBuf> {
    Some(PathBuf::from(env::var_os("LOCALAPPDATA")?).join("Rustoff").join("update"))
}

/// Vrai si cette copie vient de l'installateur et peut se remplacer sans droits
/// administrateur. En administrateur on s'abstient : exécuter avec ces droits un
/// fichier posé dans un dossier ouvert à tous les programmes serait une faille.
pub fn supported() -> bool {
    let Some(dir) = env::current_exe().ok().and_then(|e| Some(e.parent()?.to_owned())) else { return false };
    let probe = dir.join("rustoff.ecriture");
    let writable = dir.join("unins000.exe").exists() && fs::write(&probe, []).is_ok();
    let _ = fs::remove_file(probe);
    writable && !win::is_elevated()
}

/// Cherche une version plus récente, la télécharge et la vérifie.
pub fn fetch() -> Result<Option<Ready>> {
    let dir = folder().ok_or("dossier introuvable")?;
    let installer = dir.join(INSTALLER);
    // Reste de la mise à jour précédente : il tournait encore quand Rustoff a redémarré.
    let _ = fs::remove_file(&installer);
    let release: Release = serde_json::from_slice(&win::https_get(LATEST.0, LATEST.1, 4 << 20)?)?;
    if !newer(&release.tag_name, CURRENT) {
        return Ok(None);
    }
    let asset = release.assets.iter().find(|a| a.name == INSTALLER).ok_or("installateur absent")?;
    if !asset.browser_download_url.starts_with(DOWNLOADS) {
        return Err("adresse de téléchargement inattendue".into());
    }
    let expected = asset.digest.as_deref().and_then(|d| d.strip_prefix("sha256:")).ok_or("empreinte absente")?;
    let path = asset.browser_download_url.strip_prefix("https://github.com").unwrap();
    let data = win::https_get("github.com", path, 100 << 20)?;
    if !win::sha256(&data).eq_ignore_ascii_case(expected) {
        return Err("le fichier téléchargé est abîmé".into());
    }
    let version = release.tag_name.trim_start_matches('v').to_owned();
    fs::create_dir_all(&dir)?;
    fs::File::create(&installer)?.write_all(&data)?;
    let tried = fs::read_to_string(dir.join("tentative")).is_ok_and(|v| v == version);
    Ok(Some(Ready { version, installer, tried }))
}

#[derive(Clone, Copy, PartialEq)]
pub enum After {
    Show,
    Tray,
    Quit,
}

/// Lance l'installateur en silence. Rustoff doit quitter aussitôt.
pub fn install(ready: &Ready, after: After) -> Result<()> {
    fs::write(ready.installer.with_file_name("tentative"), &ready.version)?;
    let mut cmd = Command::new(&ready.installer);
    cmd.args(["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/CURRENTUSER"]);
    match after {
        After::Show => _ = cmd.arg("/relaunch=show"),
        After::Tray => _ = cmd.arg("/relaunch=tray"),
        After::Quit => {}
    }
    cmd.spawn()?;
    Ok(())
}

/// Au démarrage : vrai si la mise à jour vient de réussir.
pub fn just_updated() -> bool {
    let Some(dir) = folder() else { return false };
    let done = fs::read_to_string(dir.join("tentative")).is_ok_and(|v| v == CURRENT);
    if done {
        let _ = fs::remove_file(dir.join("tentative"));
    }
    done
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_versions_as_numbers() {
        assert!(newer("v1.10.0", "1.9.3"));
        assert!(!newer("v1.1.0", "1.1.0"));
        assert!(!newer("v1.0.9", "1.1.0"));
        assert!(!newer("n'importe quoi", "1.0.0"));
        assert!(!newer("v2.0.0-beta", "1.0.0"));
    }

    #[test]
    fn sha256_matches_the_standard() {
        assert_eq!(win::sha256(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }

    /// Demande Internet : `cargo test -- --ignored`.
    #[test]
    #[ignore]
    fn published_release_is_usable() {
        let json = win::https_get(LATEST.0, LATEST.1, 4 << 20).unwrap();
        let r: Release = serde_json::from_slice(&json).unwrap();
        assert!(parse(&r.tag_name).is_some());
        let a = r.assets.iter().find(|a| a.name == INSTALLER).unwrap();
        let path = a.browser_download_url.strip_prefix("https://github.com").unwrap();
        let data = win::https_get("github.com", path, 100 << 20).unwrap();
        assert_eq!(a.digest.as_deref().unwrap(), format!("sha256:{}", win::sha256(&data)));
        assert!(win::https_get("github.com", "/mathisadv-cpu/rustoff/nexistepas", 1 << 20).is_err());
    }
}
