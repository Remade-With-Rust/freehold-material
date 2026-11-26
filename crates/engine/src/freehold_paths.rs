//! Freehold: no absolute paths in the files a document travels in (the user's rule, first decided for Freehold
//! Texture's meshes). Where a package names another file on the host (a graph or function instance of another
//! `.sbs` package, a bitmap resource that couldn't be read and stays linked):
//!
//! - a file inside the package's folder is stored relative to the package (`libs/noise.sbs`);
//! - a file anywhere else is stored as its file name only (`noise.sbs`): no folders, drive or user name;
//! - writes that belong to no folder (the source package inside a `.mcmat`, recovery bytes) store file names only;
//! - library aliases (`sbs://`) and other `scheme://` names are not host paths and stay as they are;
//! - on open, a stored name is looked for beside the package (as upstream resolves relative names); one that
//!   can't be found is asked for once in the desktop app (`file.locatePackage`, which agents can't run: every
//!   `file.*` command is refused to them), then stored by the same rule on the next save;
//! - old files with absolute paths still open (the absolute path is followed, on this computer's drives only),
//!   and the next save strips it;
//! - a reference to another computer or a device (`\\host\share\x.sbs`, `\\?\UNC\...`, `\??\...`, `\\.\...`, a
//!   `file://host/` URL) is never followed: it is read as its file name beside the package, then this PC's link
//!   cache, then asked for, as a missing file is, so opening or cooking a received package never contacts another
//!   computer (the release audit's R9: an SMB connection hands the server the user's Windows credential hash). The
//!   check is craft-docpath's, with std's UNC, verbatim-UNC and device-namespace prefixes refused as well, and it
//!   runs before every resolve, link-cache lookup, load and locate;
//! - each PC keeps a private **link cache** in Freehold Material's app-data folder (`link-cache.json`, never in a
//!   document): document + stored name -> the absolute path where the file was found. Saves and the ask-once answer
//!   fill it; on open, a name not found beside the document is looked up there first, so the author's own PC
//!   resolves silently and another PC asks once.
//!
//! `.free-material` archives already carry every dependency and resource inside them (upstream), and `.mcmat`
//! manifests name only their own entries. Recent files and the last folder are app settings, never written into a
//! document. Written by brandkit.

use crate::commands::{CommandSpec, bad, has_package, strp};
use crate::{Result, Session};
use materialcraft_core::Package;
use serde_json::{Value as J, json};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

static CACHE_FILE: Mutex<Option<PathBuf>> = Mutex::new(None);

/// Whether a path a package names may be touched: a file on this computer by craft-docpath's check (not another
/// computer, a device, `\??\`, a URL or an unusable name), and not a path std reads as UNC, verbatim UNC or a
/// device namespace. Decided from the text alone: nothing on the disk or the network is touched.
pub fn local(path: &str) -> bool {
    use std::path::{Component, Prefix};
    if craft_docpath::classify(path) != craft_docpath::PathKind::Local {
        return false;
    }
    !matches!(
        Path::new(path).components().next(),
        Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::UNC(..) | Prefix::VerbatimUNC(..) | Prefix::DeviceNS(..))
    )
}

/// A reference a package holds, as it may be followed: itself when it is [`local`], else its file name (looked for
/// beside the package, then in this PC's link cache, then asked for), so it reads as a missing file.
pub fn followable(reference: &str) -> std::borrow::Cow<'_, str> {
    if local(reference) {
        return std::borrow::Cow::Borrowed(reference);
    }
    let name = reference.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().unwrap_or_default();
    let name = if name.is_empty() || !local(name) { "missing.sbs" } else { name };
    std::borrow::Cow::Owned(name.to_string())
}

/// Where this PC's link cache lives: Freehold Material's app-data folder (tests point it elsewhere with
/// [`set_link_cache_file`]).
pub fn link_cache_file() -> Option<PathBuf> {
    if let Some(p) = CACHE_FILE.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone() {
        return Some(p);
    }
    let base = if cfg!(windows) {
        std::env::var_os("APPDATA").map(PathBuf::from)
    } else if cfg!(target_os = "macos") {
        std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library").join("Application Support"))
    } else {
        std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local").join("share")))
    }?;
    Some(base.join("Freehold Material").join("data").join("link-cache.json"))
}

/// Points the link cache at `file` (`None`: back to the app-data folder). For tests.
pub fn set_link_cache_file(file: Option<PathBuf>) {
    *CACHE_FILE.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = file;
}

fn cache_key(document: &str, stored: &str) -> String {
    format!("{}|{stored}", crate::document_path::normalize(document))
}

fn read_cache() -> serde_json::Map<String, J> {
    let Some(file) = link_cache_file() else { return serde_json::Map::new() };
    std::fs::read(&file).ok().and_then(|b| serde_json::from_slice::<J>(&b).ok()).and_then(|v| v.as_object().cloned()).unwrap_or_default()
}

/// Remembers, on this PC only, that `stored` in `document` was found at `absolute`.
pub fn remember(entries: &[(String, String, String)]) {
    let Some(file) = link_cache_file() else { return };
    if entries.is_empty() {
        return;
    }
    let mut cache = read_cache();
    for (document, stored, absolute) in entries {
        cache.insert(cache_key(document, stored), J::String(absolute.clone()));
    }
    if let Some(dir) = file.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(bytes) = serde_json::to_vec_pretty(&J::Object(cache)) {
        let _ = std::fs::write(&file, bytes);
    }
}

/// On open: every reference of `package` (opened from `document`) that isn't a file on disk is looked up in this
/// PC's link cache, and pointed at the cached file when that exists.
pub fn apply_link_cache(package: &mut Package, document: &str) {
    let cache = read_cache();
    if cache.is_empty() {
        return;
    }
    for instance in package.graphs.iter_mut().flat_map(|graph| graph.instances_mut()) {
        let path = &instance.package;
        if path.is_empty() || path.contains("://") || !local(path) || Path::new(path).is_file() {
            continue;
        }
        if let Some(J::String(found)) = cache.get(&cache_key(document, &stored(Some(document), path)))
            && local(found)
            && Path::new(found).is_file()
        {
            instance.package = crate::document_path::normalize(found);
        }
    }
}

/// How `source` (a host path, as the session holds it: absolute) is stored in a file saved at `owner`.
pub fn stored(owner: Option<&str>, source: &str) -> String {
    if source.is_empty() || source.contains("://") {
        return source.to_string();
    }
    let source_path = crate::document_path::normalize(source);
    if let Some(owner) = owner {
        let owner = crate::document_path::normalize(owner);
        if let Some(folder) = Path::new(&owner).parent()
            && let Ok(inside) = Path::new(&source_path).strip_prefix(folder)
            && !inside.as_os_str().is_empty()
        {
            return inside.to_string_lossy().replace('\\', "/");
        }
    }
    Path::new(&source_path).file_name().map_or_else(|| source.to_string(), |name| name.to_string_lossy().into_owned())
}

/// Every host path `package` names, stored by [`stored`] for a file saved at `owner` (`None`: no folder).
/// Remembers in this PC's link cache where each package `package` refers to was found, for a save at `owner`.
pub fn remember_found(package: &Package, owner: Option<&str>) {
    let Some(owner) = owner else { return };
    let mut found = Vec::new();
    for instance in package.graphs.iter().flat_map(|graph| graph.instances()) {
        let path = &instance.package;
        if !path.is_empty() && !path.contains("://") && local(path) && Path::new(path).is_file() {
            found.push((owner.to_string(), stored(Some(owner), path), crate::document_path::normalize(path)));
        }
    }
    remember(&found);
}

pub fn store_references(package: &mut Package, owner: Option<&str>) {
    remember_found(package, owner);
    for resource in &mut package.resources {
        if !resource.source.is_empty() {
            resource.source = stored(owner, &resource.source);
        }
    }
    for instance in package.graphs.iter_mut().flat_map(|graph| graph.instances_mut()) {
        if !instance.package.is_empty() {
            instance.package = stored(owner, &instance.package);
        }
    }
}

/// Packages the session's active package refers to that couldn't be loaded (library aliases aside).
pub fn missing_packages(s: &Session) -> Vec<String> {
    let mut missing: Vec<String> = s
        .pkg
        .graphs
        .iter()
        .flat_map(|graph| graph.instances())
        .map(|instance| instance.package.clone())
        .filter(|path| !path.is_empty() && !path.contains("://") && !s.pkg.dependencies.contains_key(path) && !s.linked_sources.contains_key(path))
        .collect();
    missing.sort();
    missing.dedup();
    missing
}

pub(crate) fn specs() -> Vec<CommandSpec> {
    vec![crate::cmd!(
        "file.locatePackage",
        "Locate package",
        [],
        None,
        "{missing, path} points every reference to the package `missing` (as `file.open` reported it) at the file `path` and loads it; the next save stores it by Freehold's rule (relative inside the package's folder, else the file name)",
        has_package,
        locate
    )]
}

fn locate(s: &mut Session, p: &J) -> Result<J> {
    const CMD: &str = "file.locatePackage";
    let missing = strp(p, "missing").ok_or_else(|| bad(CMD, "`missing` is required"))?.to_string();
    let path = strp(p, "path").ok_or_else(|| bad(CMD, "`path` is required"))?;
    if !local(path) {
        return Err(bad(CMD, "a package on another computer or a device can't be linked: copy it to this computer first"));
    }
    let target = crate::document_path::normalize(path);
    if !local(&target) || !Path::new(&target).is_file() {
        return Err(bad(CMD, format!("{target} is not a file")));
    }
    let mut references = 0;
    for instance in s.pkg.graphs.iter_mut().flat_map(|graph| graph.instances_mut()) {
        if instance.package == missing {
            instance.package = target.clone();
            references += 1;
        }
    }
    if references == 0 {
        return Err(bad(CMD, format!("nothing refers to `{missing}`")));
    }
    let mut package = s.pkg.clone();
    package.dependencies = s.linked_sources.clone();
    for warning in crate::linked_files::load(&mut package) {
        s.warn(warning);
    }
    s.linked_sources.extend(package.dependencies.clone());
    s.pkg.dependencies.extend(package.dependencies);
    s.refresh_links_from(std::collections::BTreeSet::from([target.clone()]));
    if let Some(document) = s.path.clone() {
        remember(&[(document.clone(), stored(Some(&document), &missing), target.clone())]);
    }
    Ok(json!({"missing": missing, "path": target, "references": references, "unresolved": missing_packages(s)}))
}
