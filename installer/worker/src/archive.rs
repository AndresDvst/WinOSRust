use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;

use crate::files::plain;

const END: u32 = 0x0605_4b50;
const ENTRY: u32 = 0x0201_4b50;
const LOCAL: u32 = 0x0403_4b50;
const LOCAL_LEN: usize = 30;
const UNICODE_PATH: u16 = 0x7075;
const XL: u16 = 0x6c78;
const LOCATOR: &[u8] = b"PK\x06\x07";
const END_LEN: usize = 22;
const CENTRAL_CAP: u64 = 64 << 20;
const UNIX: u16 = 3;
const MAC: u16 = 19;
const LINK_MODE: u32 = 0o120_000;
const REPARSE: u32 = 0x400;

fn bad(text: String) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, text)
}

fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(bytes.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

fn safe_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with(['/', '\\'])
        && !name.chars().any(|c| c.is_control() || c == ':')
        && name
            .split(['/', '\\'])
            .all(|part| part == "." || !(part.ends_with('.') || part.ends_with(' ')))
}

fn linked(made_by: u16, external: u32) -> bool {
    let host = made_by >> 8;
    let unix_link = matches!(host, UNIX | MAC) && (external >> 16) & 0o170_000 == LINK_MODE;
    unix_link || external & REPARSE != 0
}

fn extras_ok(mut extra: &[u8]) -> bool {
    while !extra.is_empty() {
        let (Some(id), Some(len)) = (u16_at(extra, 0), u16_at(extra, 2)) else {
            return false;
        };
        let len = usize::from(len);
        if id == UNICODE_PATH || id == XL || extra.len() < 4 + len {
            return false;
        }
        extra = &extra[4 + len..];
    }
    true
}

fn read_at(file: &mut File, at: u64, len: usize) -> io::Result<Vec<u8>> {
    file.seek(SeekFrom::Start(at))?;
    let mut bytes = vec![0; len];
    file.read_exact(&mut bytes)?;
    Ok(bytes)
}

pub fn check_zip(path: &Path) -> io::Result<Vec<String>> {
    let mut file = File::open(path)?;
    let len = file.metadata()?.len();
    let not_zip = || bad("el archivo no es un zip".into());
    if len < (LOCAL_LEN + END_LEN) as u64 || u32_at(&read_at(&mut file, 0, 4)?, 0) != Some(LOCAL) {
        return Err(not_zip());
    }
    let end_at = len - END_LEN as u64;
    let end = read_at(&mut file, end_at, END_LEN)?;
    if u32_at(&end, 0) != Some(END) {
        return Err(bad(
            "el zip no puede llevar comentario ni nada tras su final".into(),
        ));
    }
    let end = end.as_slice();
    let field = |i| u16_at(end, i).ok_or_else(|| bad("el final del zip está cortado".into()));
    let (disk, start_disk, here, total) = (field(4)?, field(6)?, field(8)?, field(10)?);
    let size = u32_at(end, 12).unwrap_or(u32::MAX);
    let offset = u32_at(end, 16).unwrap_or(u32::MAX);
    if disk != 0 || start_disk != 0 || here != total || total == u16::MAX {
        return Err(bad(
            "zip partido en varios trozos o zip64: no se admite".into()
        ));
    }
    if size == u32::MAX
        || offset == u32::MAX
        || u64::from(size) > CENTRAL_CAP
        || u64::from(offset) + u64::from(size) != end_at
        || field(20)? != 0
    {
        return Err(bad("el índice del zip no es válido".into()));
    }
    let central = read_at(&mut file, u64::from(offset), size as usize)?;
    if central.windows(4).any(|w| w == LOCATOR) {
        return Err(bad("el zip trae restos de zip64: no se admite".into()));
    }
    let mut names = Vec::with_capacity(usize::from(total));
    let broken = || bad("el índice del zip está dañado".into());
    let mut pos = 0;
    for _ in 0..total {
        if u32_at(&central, pos) != Some(ENTRY) {
            return Err(broken());
        }
        let made_by = u16_at(&central, pos + 4).ok_or_else(broken)?;
        let name_len = usize::from(u16_at(&central, pos + 28).ok_or_else(broken)?);
        let extra = usize::from(u16_at(&central, pos + 30).ok_or_else(broken)?);
        let comment = usize::from(u16_at(&central, pos + 32).ok_or_else(broken)?);
        let external = u32_at(&central, pos + 38).ok_or_else(broken)?;
        let local_at = u32_at(&central, pos + 42).ok_or_else(broken)?;
        let raw = central
            .get(pos + 46..pos + 46 + name_len)
            .ok_or_else(broken)?;
        let extras = central
            .get(pos + 46 + name_len..pos + 46 + name_len + extra)
            .ok_or_else(broken)?;
        if !extras_ok(extras) {
            return Err(bad("el zip trae campos extra no admitidos".into()));
        }
        if u64::from(local_at) + LOCAL_LEN as u64 > u64::from(offset) {
            return Err(broken());
        }
        let head = read_at(&mut file, u64::from(local_at), LOCAL_LEN)?;
        let local_name = usize::from(u16_at(&head, 26).ok_or_else(broken)?);
        let local_extra = usize::from(u16_at(&head, 28).ok_or_else(broken)?);
        let rest_len = local_name + local_extra;
        if u32_at(&head, 0) != Some(LOCAL)
            || u64::from(local_at) + (LOCAL_LEN + rest_len) as u64 > u64::from(offset)
        {
            return Err(broken());
        }
        let rest = read_at(&mut file, u64::from(local_at) + LOCAL_LEN as u64, rest_len)?;
        if rest[..local_name] != *raw {
            return Err(bad(
                "el zip trae nombres distintos en el índice y en los datos".into(),
            ));
        }
        if !extras_ok(&rest[local_name..]) {
            return Err(bad("el zip trae campos extra no admitidos".into()));
        }
        let name = std::str::from_utf8(raw)
            .map_err(|_| bad("el zip trae un nombre que no es UTF-8".into()))?;
        if !safe_name(name) {
            return Err(bad(format!("el zip trae una ruta no segura: «{name}»")));
        }
        if linked(made_by, external) {
            return Err(bad(format!("el zip trae un enlace: «{name}»")));
        }
        names.push(name.to_owned());
        pos += 46 + name_len + extra + comment;
    }
    if pos != central.len() {
        return Err(broken());
    }
    Ok(names)
}

fn key(name: &str) -> String {
    name.split(['/', '\\'])
        .filter(|part| !part.is_empty() && *part != ".")
        .collect::<Vec<_>>()
        .join("/")
        .to_lowercase()
}

fn walk(dir: &Path, base: &str, allowed: &BTreeSet<String>) -> io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        plain(&path)?;
        let rel = format!("{base}{}", entry.file_name().to_string_lossy());
        if !allowed.contains(&rel.to_lowercase()) {
            return Err(bad(format!("«{rel}» no está en el índice del zip")));
        }
        if fs::symlink_metadata(&path)?.is_dir() {
            walk(&path, &format!("{rel}/"), allowed)?;
        }
    }
    Ok(())
}

pub fn only_listed(dir: &Path, names: &[String]) -> io::Result<()> {
    let mut allowed = BTreeSet::new();
    for name in names {
        let key = key(name);
        let mut at = 0;
        while let Some(slash) = key[at..].find('/') {
            allowed.insert(key[..at + slash].to_owned());
            at += slash + 1;
        }
        allowed.insert(key);
    }
    walk(dir, "", &allowed)
}
