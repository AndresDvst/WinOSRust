use winosrust_core::appx::{APPX_SCRIPT, REMOVABLE, Removed, parse_removed};

fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| (*s).to_owned()).collect()
}

#[test]
fn the_removable_list_is_the_seven_apps() {
    assert_eq!(REMOVABLE.len(), 7);
    assert!(REMOVABLE.contains(&("Noticias", "Microsoft.BingNews")));
    assert!(
        !REMOVABLE
            .iter()
            .any(|(_, p)| p.contains("Store") || p.contains("AppInstaller"))
    );
}

#[test]
fn the_script_removes_for_every_user_and_the_image() {
    assert!(APPX_SCRIPT.contains("Remove-AppxPackage -AllUsers"));
    assert!(APPX_SCRIPT.contains("Remove-AppxProvisionedPackage -Online"));
}

#[test]
fn parse_removed_reads_only_the_asked_names() {
    let text = "\u{feff}ok Microsoft.BingNews\r\nmissing Clipchamp.Clipchamp\r\nfailed Microsoft.Copilot  Acceso\u{202e} denegado\r\nok Microsoft.WindowsStore\r\nbogus\r\n";
    let asked = names(&[
        "Microsoft.BingNews",
        "Clipchamp.Clipchamp",
        "Microsoft.Copilot",
        "Microsoft.WindowsCalculator",
    ]);
    assert_eq!(
        parse_removed(text, &asked),
        Removed {
            removed: names(&["Microsoft.BingNews"]),
            missing: names(&["Clipchamp.Clipchamp"]),
            failed: vec![
                ("Microsoft.Copilot".into(), "Acceso denegado".into()),
                ("Microsoft.WindowsCalculator".into(), String::new()),
            ],
        }
    );
}

#[test]
fn a_failure_wins_over_a_success_for_the_same_name() {
    let text = "ok Microsoft.BingNews\nfailed Microsoft.BingNews 0x80073CFA\n";
    let got = parse_removed(text, &names(&["Microsoft.BingNews"]));
    assert!(got.removed.is_empty());
    assert_eq!(
        got.failed,
        vec![("Microsoft.BingNews".into(), "0x80073CFA".into())]
    );
}

#[test]
fn a_partial_removal_counts_as_removed_and_keeps_why() {
    let text = "partial Microsoft.BingNews 0x80070005\npartial Clipchamp.Clipchamp x\nfailed Clipchamp.Clipchamp y\n";
    let got = parse_removed(text, &names(&["Microsoft.BingNews", "Clipchamp.Clipchamp"]));
    assert_eq!(got.removed, names(&["Microsoft.BingNews"]));
    assert_eq!(
        got.failed,
        vec![
            (
                "Microsoft.BingNews".into(),
                "se quitó para las cuentas actuales, pero no de la imagen: 0x80070005".into()
            ),
            ("Clipchamp.Clipchamp".into(), "y".into()),
        ]
    );
}

#[test]
fn the_script_checks_names_and_removes_bundles_first() {
    assert!(APPX_SCRIPT.contains(r"'\A[A-Za-z0-9._-]+\z'"));
    assert!(APPX_SCRIPT.contains("-PackageTypeFilter Main, Bundle"));
    let bundle = APPX_SCRIPT.find("Where-Object IsBundle").expect("bundles");
    let main = APPX_SCRIPT
        .find("-PackageTypeFilter Main -Name")
        .expect("mains");
    assert!(bundle < main);
    assert_eq!(
        APPX_SCRIPT
            .matches("Get-AppxProvisionedPackage -Online")
            .count(),
        2
    );
    assert!(APPX_SCRIPT.contains("partial {0} {1}"));
}
