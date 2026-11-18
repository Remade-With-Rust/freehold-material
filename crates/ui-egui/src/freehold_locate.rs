//! Freehold: a package an opened document refers to and can't find (it was stored by file name, or under a folder
//! that isn't here) is asked for once: the desktop app shows a file dialog for it, and the answer goes to
//! `file.locatePackage`, so the next save stores it by Freehold's rule (relative inside the package's folder, else
//! the file name). Each missing package is asked for once per path per run; a cancelled dialog isn't repeated.
//! Written by brandkit.

use std::collections::BTreeSet;
use std::sync::Mutex;

use serde_json::json;

use crate::MaterialCraftApp;
use crate::native_dialogs::Then;

static ASKED: Mutex<BTreeSet<(String, String)>> = Mutex::new(BTreeSet::new());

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
