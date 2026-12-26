const TABLE: &str = include_str!("../data/winget-return-codes.md");

const REBOOT: [&str; 2] = [
    "APPINSTALLER_CLI_ERROR_INSTALL_REBOOT_REQUIRED_TO_FINISH",
    "APPINSTALLER_CLI_ERROR_INSTALL_REBOOT_INITIATED",
];

const ALREADY_INSTALLED: [&str; 5] = [
    "APPINSTALLER_CLI_ERROR_PACKAGE_ALREADY_INSTALLED",
    "APPINSTALLER_CLI_ERROR_INSTALL_ALREADY_INSTALLED",
    "APPINSTALLER_CLI_ERROR_INSTALL_DOWNGRADE",
    "APPINSTALLER_CLI_ERROR_UPDATE_NOT_APPLICABLE",
    "APPINSTALLER_CLI_ERROR_FONT_ALREADY_INSTALLED",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WingetClass {
    Ok,
    Reboot,
    AlreadyInstalled,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WingetCode {
    pub code: i32,
    pub class: WingetClass,
    pub symbol: Option<&'static str>,
    pub text: Option<&'static str>,
}

fn class_of(symbol: &str) -> WingetClass {
    if REBOOT.contains(&symbol) {
        WingetClass::Reboot
    } else if ALREADY_INSTALLED.contains(&symbol) {
        WingetClass::AlreadyInstalled
    } else {
        WingetClass::Failed
    }
}

pub fn codes() -> Vec<WingetCode> {
    TABLE
        .lines()
        .filter_map(|line| {
            let cells: Vec<&str> = line.split('|').map(str::trim).collect();
            match cells.as_slice() {
                ["", hex, dec, symbol, text, ""] if hex.starts_with("0x") => {
                    dec.parse().ok().map(|code| WingetCode {
                        code,
                        class: class_of(symbol),
                        symbol: Some(*symbol),
                        text: Some(*text),
                    })
                }
                _ => None,
            }
        })
        .collect()
}

pub fn user_scope_refused(code: i32) -> bool {
    classify(code).symbol == Some("APPINSTALLER_CLI_ERROR_ADMIN_CONTEXT_ACTION_PROHIBITED")
}

pub fn classify(code: i32) -> WingetCode {
    if code == 0 {
        return WingetCode {
            code,
            class: WingetClass::Ok,
            symbol: None,
            text: None,
        };
    }
    codes()
        .into_iter()
        .find(|c| c.code == code)
        .unwrap_or(WingetCode {
            code,
            class: WingetClass::Failed,
            symbol: None,
            text: None,
        })
}
