use std::fs;
use std::path::{Path, PathBuf};

use winosrust_worker::files::{
    ERROR, ERROR_CAP, LINE, machine_run, new_run_id, note_error, run_id, user_run,
};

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

#[test]
fn error_lines_are_clean_short_and_the_file_stops_growing() {
    let machine = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("note-error");
    let _ = fs::remove_dir_all(&machine);
    fs::create_dir_all(&machine).expect("machine");
    note_error(&machine, None, "bad\u{1b}[31m\r\nline\u{7}\ttab").expect("note");
    note_error(&machine, None, &"é".repeat(LINE * 2)).expect("long");
    let text = fs::read_to_string(machine.join(ERROR)).expect("error.txt");
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines[0], "bad [31m  line  tab");
    assert_eq!(lines[1].chars().count(), LINE);
    for _ in 0..1000 {
        note_error(&machine, None, &"x".repeat(LINE)).expect("fill");
    }
    let size = fs::metadata(machine.join(ERROR)).expect("size").len();
    assert!(size <= ERROR_CAP, "{size}");
    assert!(size > ERROR_CAP - 2 * LINE as u64, "{size}");
}

#[cfg(unix)]
#[test]
fn emptying_the_temp_folder_keeps_it_and_never_follows_links() {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("empty-dir");
    let _ = fs::remove_dir_all(&root);
    let temp = root.join("temp");
    let outside = root.join("outside");
    fs::create_dir_all(temp.join("nested").join("deeper")).expect("nested");
    fs::create_dir_all(&outside).expect("outside");
    fs::write(outside.join("keep.txt"), "keep").expect("keep");
    fs::write(temp.join("a.tmp"), "a").expect("a");
    fs::write(temp.join("nested").join("deeper").join("b.tmp"), "b").expect("b");
    std::os::unix::fs::symlink(&outside, temp.join("link")).expect("link");
    std::os::unix::fs::symlink(&outside, temp.join("nested").join("link")).expect("nested link");
    winosrust_worker::files::empty_dir(&temp).expect("empty");
    assert!(temp.is_dir());
    assert_eq!(fs::read_dir(&temp).expect("read").count(), 0);
    assert_eq!(
        fs::read_to_string(outside.join("keep.txt")).expect("kept"),
        "keep"
    );
    winosrust_worker::files::empty_dir(&root.join("missing"))
        .expect("a missing folder is already empty");
}
