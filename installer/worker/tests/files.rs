use std::path::Path;

use winosrust_worker::files::{machine_run, new_run_id, run_id, user_run};

#[test]
fn the_run_id_is_the_folder_of_the_selection() {
    let user = Path::new("/tmp/u/WinOSRust");
    let path = user_run(user, "r-20261226-1").join("selection.json");
    assert_eq!(run_id(&path).ok().as_deref(), Some("r-20261226-1"));
    for bad in ["..", "a.b", "a b", "r\u{e9}", &"x".repeat(65)] {
        let path = Path::new("/tmp/u/runs").join(bad).join("selection.json");
        assert!(run_id(&path).is_err(), "{bad:?}");
    }
    assert!(run_id(Path::new("selection.json")).is_err());
    assert_eq!(
        machine_run(Path::new("/m"), "r1"),
        Path::new("/m").join("runs").join("r1")
    );
}

#[test]
fn new_run_ids_are_valid_and_differ() {
    let a = new_run_id();
    let b = new_run_id();
    assert_ne!(a, b);
    for id in [a, b] {
        let path = Path::new("/u")
            .join("runs")
            .join(&id)
            .join("selection.json");
        assert_eq!(run_id(&path).ok(), Some(id));
    }
}
