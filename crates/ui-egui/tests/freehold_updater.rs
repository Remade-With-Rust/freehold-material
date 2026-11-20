//! FH-21, the updater's identity. Upstream MaterialCraft names itself `materialcraft` / "MaterialCraft"
//! (developer storytold) in `UPDATE_APP`; Freehold Material overrides id, name and developer (Photo's rule),
//! so the update prompt names Freehold Material and an approved-release file (`FREEHOLD_APPROVED_RELEASE`,
//! `app: "freehold-material"`) is taken as this program's, not refused as another tool's. Written by brandkit.

#[test]
fn the_updater_knows_freehold_material_by_its_own_id() {
    let app = &materialcraft_ui_egui::UPDATE_APP;
    assert_eq!(app.id, "freehold-material");
    assert_eq!(app.name, "Freehold Material");
    assert_eq!(app.developer, "Freehold");
    assert!(app.repo.starts_with("freehold/"), "{}", app.repo);
}
