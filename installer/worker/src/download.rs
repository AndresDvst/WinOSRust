use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::Path;
use std::time::Duration;

use winosrust_core::args::{SystemRoot, curl, curl_status};
use winosrust_core::catalog::Source;
use winosrust_core::fetch::{Sha256, hex, redirect_allowed};
use winosrust_core::run::StepStatus;

use crate::exec::Outcome;
use crate::process::Runner;
use crate::system::{launch_failed, timed_out};

pub const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(30 * 60);
const HOPS: usize = 5;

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
    if let Some((name, _)) = headers.iter().find(|(n, v)| !header_ok(n, v)) {
        return Err(Outcome::failed(&format!(
            "La cabecera «{name}» del catálogo no es válida."
        )));
    }
    let mut url = url.to_owned();
    for _ in 0..=HOPS {
        if !redirect_allowed(source, &url) {
            discard(out);
            return Err(Outcome::failed(&format!(
                "La descarga intentó ir a un sitio no permitido: {url}"
            )));
        }
        discard(out);
        let cmd = curl(root, &url, &text(out), headers, DOWNLOAD_TIMEOUT);
        let result = match runner.run(&cmd, DOWNLOAD_TIMEOUT + Duration::from_secs(60)) {
            Err(err) => return Err(launch_failed(&cmd, &err)),
            Ok(result) if result.timed_out => {
                discard(out);
                return Err(timed_out(result, DOWNLOAD_TIMEOUT));
            }
            Ok(result) => result,
        };
        if result.code != Some(0) {
            discard(out);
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
        match curl_status(&result.tail) {
            Some((200, _)) => return Ok(()),
            Some((301 | 302 | 303 | 307 | 308, next)) if !next.is_empty() => url = next,
            other => {
                discard(out);
                let code = other.map_or_else(|| "ninguna".to_owned(), |(c, _)| c.to_string());
                return Err(Outcome::failed(&format!(
                    "La descarga respondió con un código inesperado ({code})."
                )));
            }
        }
    }
    discard(out);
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
