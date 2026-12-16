use larp_hle::runtime::Title;
use std::path::Path;

#[test]
fn absent_and_invalid_title_id_resolve_to_same_persistence_namespace() {
    let root = Path::new("synthetic-profile-dir");
    let resolve = |manifest| {
        let mut title = Title::from_manifest(manifest);
        title.storage = root.join(format!("{:08X}", title.id)).join("storage");
        (title.id, title.saves(), title.settings_file())
    };
    let missing = resolve("");
    let invalid = resolve("<Game><TitleId>bogus</TitleId></Game>");
    assert_eq!(missing, invalid);
    assert_eq!(missing.0, 0);
    assert!(missing.1.ends_with(Path::new("00000000").join("saves")));
    assert!(missing.2.ends_with(Path::new("00000000").join("settings.ini")));
    assert_ne!(missing, resolve("<Game><TitleId>01234567</TitleId></Game>"));
    println!("Actual VODKA Title::from_manifest: missing and invalid identities both resolve to {:08X}", missing.0);
}

#[test]
fn second_session_loader_registration_keeps_the_first_handler() {
    use larp_hle::runtime::{load_title_dll, set_title_dll_loader};
    set_title_dll_loader(Box::new(|_| Ok(Some(101))));
    set_title_dll_loader(Box::new(|_| Ok(Some(202))));
    assert_eq!(load_title_dll("fixture.dll").unwrap(), Some(101));
    println!("Actual VODKA runtime: second DLL-loader registration still calls the first handler");
}
