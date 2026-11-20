//! Freehold: a package an opened document refers to and can't find (it was stored by file name, or under a folder
//! that isn't here) is asked for once: the desktop app shows a file dialog for it, and the answer goes to
//! `file.locatePackage`, so the next save stores it by Freehold's rule (relative inside the package's folder, else
//! the file name) and this PC's link cache remembers it. Each missing package is asked for once per path per run;
//! a cancelled dialog isn't repeated.
//!
//! A person opening a document asks: the Open dialog, Recent files, the explorer, a dropped file, and the app
//! started with the document (a double-click in Explorer, or a path on its command line), which asks on the app's
//! first frames. Agents never get a dialog: the control channel runs `file.open` without one and is refused
//! `file.locatePackage`, MCP and `serve` run commands only, and a scripted launch (`--control`, or
//! `MATERIALCRAFT_NO_PREFS`) isn't asked about the document it was started with. Written by brandkit.

use std::collections::BTreeSet;
use std::sync::Mutex;

use serde_json::json;

use crate::MaterialCraftApp;
use crate::native_dialogs::Then;

static ASKED: Mutex<BTreeSet<(String, String)>> = Mutex::new(BTreeSet::new());
/// The document a person started the app with, asked about on the first frame of the app that holds it.
static AT_LAUNCH: Mutex<Option<String>> = Mutex::new(None);

/// Whether a launch with a document asks for its missing packages: only a run a person started (not `--control`,
/// not a throwaway-preferences run, which is how agents and tests start the app).
pub fn asks_at_launch(control: Option<u16>, throwaway_prefs: bool) -> bool {
    control.is_none() && !throwaway_prefs
}

/// main.rs: the app was started by a person with the document at `path` (the session's path once opened).
pub fn ask_at_launch(path: &str) {
    *AT_LAUNCH.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(path.to_string());
}

/// Every frame: the first frame of the app holding the document it was started with asks about it once.
pub(crate) fn launch(app: &mut MaterialCraftApp) {
    let mut pending = AT_LAUNCH.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if pending.is_none() || *pending != app.session.path {
        return;
    }
    *pending = None;
    drop(pending);
    ask(app);
}

/// Ask for the active document's next missing package, if there is one not asked for yet.
pub(crate) fn ask(app: &mut MaterialCraftApp) {
    let owner = app.session.path.clone().unwrap_or_default();
    let missing = materialcraft_engine::freehold_paths::missing_packages(&app.session);
    let mut asked = ASKED.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(next) = missing.into_iter().find(|m| !asked.contains(&(owner.clone(), m.clone()))) else { return };
    asked.insert((owner, next.clone()));
    drop(asked);
    let name = std::path::Path::new(&next).file_name().map_or_else(|| next.clone(), |n| n.to_string_lossy().into_owned());
    let dialog = craft_dialogs::FileDialog::open().file_name(name).filter("SBS XML Package (*.sbs)", &["sbs"]);
    crate::native_dialogs::ask(app, dialog, Then::LocatePackage { document: app.session.document_id, missing: next });
}

/// The person picked `picked` for `missing` in `document`.
pub(crate) fn located(app: &mut MaterialCraftApp, document: u64, missing: &str, picked: &str) {
    if app.session.document_id != document {
        return;
    }
    if app.run("file.locatePackage", json!({"missing": missing, "path": picked})).is_some() {
        ask(app);
    }
}

#[cfg(test)]
#[path = "freehold_locate.test.rs"]
mod tests;
