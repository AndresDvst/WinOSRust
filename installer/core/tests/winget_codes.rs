use winosrust_core::winget_codes::{WingetClass, classify, codes, user_scope_refused};

#[test]
fn success_and_reboot_codes() {
    let ok = classify(0);
    assert_eq!(ok.class, WingetClass::Ok);
    for code in [0x8A150109_u32, 0x8A15010B] {
        assert_eq!(
            classify(code as i32).class,
            WingetClass::Reboot,
            "{code:#X}"
        );
    }
    let reboot = classify(-1978334967);
    assert_eq!(
        reboot.symbol,
        Some("APPINSTALLER_CLI_ERROR_INSTALL_REBOOT_REQUIRED_TO_FINISH")
    );
    assert_eq!(reboot.text, Some("Restart your PC to finish installation."));
}

#[test]
fn already_installed_codes() {
    for code in [
        0x8A150061_u32,
        0x8A15010D,
        0x8A15010E,
        0x8A15002B,
        0x8A150089,
    ] {
        assert_eq!(
            classify(code as i32).class,
            WingetClass::AlreadyInstalled,
            "{code:#X}"
        );
    }
}

#[test]
fn everything_else_fails_with_its_official_text() {
    let no_network = classify(0x8A150107_u32 as i32);
    assert_eq!(no_network.class, WingetClass::Failed);
    assert_eq!(
        no_network.text,
        Some(
            "This application requires internet connectivity. Connect to a network then try again."
        )
    );
    let reboot_first = classify(0x8A15010A_u32 as i32);
    assert_eq!(reboot_first.class, WingetClass::Failed);
    let unknown = classify(12345);
    assert_eq!(unknown.class, WingetClass::Failed);
    assert_eq!((unknown.symbol, unknown.text), (None, None));
}

#[test]
fn the_table_is_complete_and_unique() {
    let all = codes();
    assert_eq!(all.len(), 203);
    let mut seen = std::collections::BTreeSet::new();
    for c in &all {
        assert!(seen.insert(c.code), "{:#X} twice", c.code);
        assert!(c.symbol.is_some_and(|s| !s.is_empty()));
        assert!(c.text.is_some_and(|t| !t.is_empty()));
    }
}

#[test]
fn only_the_admin_context_refusal_asks_for_a_machine_retry() {
    assert!(user_scope_refused(0x8A15007D_u32 as i32));
    assert!(!user_scope_refused(0));
    assert!(!user_scope_refused(0x8A150019_u32 as i32));
}
