use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::Path;
use std::time::{Duration, Instant};

use winosrust_core::args::{Caps, DOWNLOAD_CAPS, ICON_CAPS, SystemRoot, curl, curl_response};
use winosrust_core::catalog::Source;
use winosrust_core::fetch::{Sha256, hex, icon_allowed, redirect_allowed};
use winosrust_core::run::StepStatus;

use crate::exec::Outcome;
use crate::installers::MISMATCH;
use crate::process::{CmdResult, Runner};
use crate::system::{launch_failed, timed_out};

pub const DOWNLOAD_BUDGET: Duration = DOWNLOAD_CAPS.budget;
const GRACE: Duration = Duration::from_secs(60);
pub const DOWNLOAD_LIMIT: Duration =
    Duration::from_secs(DOWNLOAD_BUDGET.as_secs() + GRACE.as_secs());
const HOPS: usize = 5;
const HEADERS_CAP: u64 = 64 << 10;

pub fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

pub fn discard(path: &Path) {
    let _ = fs::remove_file(path);
}

fn header_ok(name: &str, value: &str) -> bool {
    !name.is_empty()
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        && !value.chars().any(char::is_control)
}

pub fn fetch<R: Runner>(
    runner: &mut R,
    root: &SystemRoot,
    source: &Source,
    url: &str,
    headers: &BTreeMap<String, String>,
    out: &Path,
) -> Result<(), Outcome> {
    fetch_from(
        runner,
        root,
        &DOWNLOAD_CAPS,
        &|next| redirect_allowed(source, next),
        url,
        headers,
        out,
    )
}

pub fn fetch_icon<R: Runner>(
    runner: &mut R,
    root: &SystemRoot,
    url: &str,
    out: &Path,
) -> Result<(), Outcome> {
    fetch_from(
        runner,
        root,
        &ICON_CAPS,
        &icon_allowed,
        url,
        &BTreeMap::new(),
        out,
    )
}

fn fetch_from<R: Runner>(
    runner: &mut R,
    root: &SystemRoot,
    caps: &Caps,
    allowed: &dyn Fn(&str) -> bool,
    url: &str,
    headers: &BTreeMap<String, String>,
    out: &Path,
) -> Result<(), Outcome> {
    if let Some((name, _)) = headers.iter().find(|(n, v)| !header_ok(n, v)) {
        return Err(Outcome::failed(&format!(
            "La cabecera «{name}» del catálogo no es válida."
        )));
    }
    let dump = out.with_extension("headers");
    let result = hops(runner, root, caps, allowed, url, headers, out, &dump);
    discard(&dump);
    if result.is_err() {
        discard(out);
    }
    result
}

fn read_headers(path: &Path) -> io::Result<String> {
    let mut bytes = Vec::new();
    File::open(path)?
        .take(HEADERS_CAP)
        .read_to_end(&mut bytes)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

fn resolve(current: &str, location: &str) -> String {
    if location.contains("://") {
        return location.to_owned();
    }
    let rest = current.split_once("://").map_or("", |(_, rest)| rest);
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if let Some(other) = location.strip_prefix("//") {
        return format!("https://{other}");
    }
    if location.starts_with('/') {
        return format!("https://{host}{location}");
    }
    let path = rest[host.len()..]
        .split(['?', '#'])
        .next()
        .unwrap_or_default();
    let dir = path.rfind('/').map_or("/", |at| &path[..=at]);
    format!("https://{host}{dir}{location}")
}

#[allow(clippy::too_many_arguments)]
fn hops<R: Runner>(
    runner: &mut R,
    root: &SystemRoot,
    caps: &Caps,
    allowed: &dyn Fn(&str) -> bool,
    url: &str,
    headers: &BTreeMap<String, String>,
    out: &Path,
    dump: &Path,
) -> Result<(), Outcome> {
    let deadline = Instant::now() + caps.budget;
    let mut url = url.to_owned();
    for _ in 0..=HOPS {
        if !allowed(&url) {
            return Err(Outcome::failed(&format!(
                "La descarga intentó ir a un sitio no permitido: {url}"
            )));
        }
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(timed_out(
                CmdResult {
                    code: None,
                    tail: Vec::new(),
                    timed_out: true,
                },
                caps.budget,
            ));
        }
        discard(out);
        discard(dump);
        let cmd = curl(root, &url, &text(out), &text(dump), headers, caps, left);
        let result = match runner.run(&cmd, left + GRACE.min(caps.budget)) {
            Err(err) => return Err(launch_failed(&cmd, &err)),
            Ok(result) if result.timed_out => return Err(timed_out(result, caps.budget)),
            Ok(result) => result,
        };
        if result.code != Some(0) {
            let mut tail = result.tail;
            tail.push(format!(
                "La descarga falló (curl devolvió {}).",
                result
                    .code
                    .map_or_else(|| "sin código".to_owned(), |c| c.to_string())
            ));
            return Err(Outcome {
                code: result.code.map(i64::from),
                tail,
                ..Outcome::new(StepStatus::Failed)
            });
        }
        let response = read_headers(dump).map_err(|err| {
            Outcome::failed(&format!(
                "No se pudo leer la respuesta de la descarga: {err}"
            ))
        })?;
        match curl_response(&response) {
            Some((200, _)) => return Ok(()),
            Some((301 | 302 | 303 | 307 | 308, Some(next))) if !next.is_empty() => {
                url = resolve(&url, &next);
            }
            other => {
                let code = other.map_or_else(|| "ninguna".to_owned(), |(c, _)| c.to_string());
                return Err(Outcome::failed(&format!(
                    "La descarga respondió con un código inesperado ({code})."
                )));
            }
        }
    }
    Err(Outcome::failed("La descarga dio demasiadas redirecciones."))
}

pub fn sha256_file(path: &Path) -> io::Result<String> {
    let mut file = File::open(path)?;
    let mut sha = Sha256::default();
    let mut buf = vec![0; 1 << 16];
    loop {
        let n = match file.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(err),
        };
        sha.update(&buf[..n]);
    }
    Ok(hex(&sha.finish()))
}

pub fn fetch_pinned<R: Runner>(
    runner: &mut R,
    root: &SystemRoot,
    source: &Source,
    url: &str,
    sha256: &str,
    out: &Path,
) -> Result<(), Outcome> {
    fetch(runner, root, source, url, &BTreeMap::new(), out)?;
    match sha256_file(out) {
        Ok(found) if found == sha256 => Ok(()),
        Ok(_) => {
            discard(out);
            Err(Outcome::failed(MISMATCH))
        }
        Err(err) => {
            discard(out);
            Err(Outcome::failed(&format!(
                "No se pudo leer la descarga: {err}"
            )))
        }
    }
}
