use winosrust_core::fetch::version;

#[derive(Debug, Default, PartialEq, Eq)]
pub struct MsiLog {
    pub product: Option<String>,
    pub installed: bool,
}

fn decode(bytes: &[u8]) -> String {
    match bytes {
        [0xFF, 0xFE, rest @ ..] => String::from_utf16_lossy(
            &rest
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| u16::from_le_bytes(*c))
                .collect::<Vec<_>>(),
        ),
        _ => String::from_utf8_lossy(bytes).into_owned(),
    }
}

fn guid(code: &str) -> bool {
    let Some(inner) = code.strip_prefix('{').and_then(|c| c.strip_suffix('}')) else {
        return false;
    };
    let parts: Vec<&str> = inner.split('-').collect();
    parts.iter().map(|p| p.len()).eq([8, 4, 4, 4, 12])
        && parts
            .iter()
            .all(|p| p.chars().all(|c| c.is_ascii_hexdigit()))
}

pub fn msi_log(bytes: &[u8]) -> MsiLog {
    let mut log = MsiLog::default();
    for line in decode(bytes).lines() {
        if let Some((_, code)) = line.split_once("Property(S): ProductCode = ") {
            let code = code.trim();
            if guid(code) {
                log.product = Some(code.to_ascii_uppercase());
            }
        }
        let installed = ["Property(S): Installed = ", "Property(C): Installed = "]
            .iter()
            .find_map(|key| line.split_once(key));
        if installed.is_some_and(|(_, value)| !value.trim().is_empty()) {
            log.installed = true;
        }
    }
    log
}

fn rdns(dn: &str) -> Option<Vec<(String, String)>> {
    let mut out = Vec::new();
    let mut chars = dn.chars().peekable();
    loop {
        let mut key = String::new();
        for c in chars.by_ref() {
            if c == '=' {
                break;
            }
            key.push(c);
        }
        while chars.peek() == Some(&' ') {
            chars.next();
        }
        let mut value = String::new();
        if chars.peek() == Some(&'"') {
            chars.next();
            loop {
                match chars.next()? {
                    '"' if chars.peek() == Some(&'"') => {
                        chars.next();
                        value.push('"');
                    }
                    '"' => break,
                    c => value.push(c),
                }
            }
            while chars.peek() == Some(&' ') {
                chars.next();
            }
            if !matches!(chars.peek(), None | Some(',')) {
                return None;
            }
        } else {
            while let Some(&c) = chars.peek() {
                if c == ',' {
                    break;
                }
                if c == '"' {
                    return None;
                }
                value.push(c);
                chars.next();
            }
        }
        let key = key.trim();
        if key.is_empty() {
            return None;
        }
        out.push((key.to_ascii_uppercase(), value.trim().to_owned()));
        match chars.next() {
            None => return Some(out),
            Some(',') => {}
            Some(_) => return None,
        }
    }
}

fn only<'a>(fields: &'a [(String, String)], key: &str) -> Option<&'a str> {
    let mut found = fields.iter().filter(|(k, _)| k == key);
    let first = found.next()?;
    found.next().is_none().then_some(first.1.as_str())
}

pub fn trusted(report: &str, publisher: &str, min_version: Option<&str>) -> bool {
    let value = |key: &str| {
        report
            .lines()
            .find_map(|l| l.trim_end_matches('\r').strip_prefix(key))
    };
    let signed = value("status=") == Some("Valid")
        && value("chain=") == Some("True")
        && value("root=") == Some("True");
    let fields = value("subject=").and_then(rdns).unwrap_or_default();
    let named = only(&fields, "CN") == Some(publisher)
        && only(&fields, "O") == Some(publisher)
        && only(&fields, "C") == Some("US");
    let recent = match min_version {
        None => true,
        Some(min) => match (value("version=").and_then(version), version(min)) {
            (Some(mut found), Some(mut min)) => {
                found.resize(4, 0);
                min.resize(4, 0);
                found >= min
            }
            _ => false,
        },
    };
    signed && named && recent
}
