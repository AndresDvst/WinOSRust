use std::fs;
use std::io;

use winosrust_core::atomic::write_atomic;
use winosrust_core::catalog::{Action, FileMode, Hive, RegType};
use winosrust_core::config::{Roots, block, expand, json_merge};
use winosrust_core::fetch::{Sha256, hex};
use winosrust_core::plan::Step;
use winosrust_core::run::StepStatus;
use winosrust_core::state::{ENV_KEY, UndoEntry, VALUE_CAP, backup_name};

use crate::exec::Outcome;
use crate::files::{read_optional, reparse};
use crate::installers::folder;
use crate::process::Runner;
use crate::system::System;

pub const NO_USER: &str = "No se encontraron tus carpetas de usuario (AppData y Documentos).";
pub(crate) const NO_SETTINGS: &str = "Este proceso no puede escribir en el registro de Windows.";
const FILE_CAP: u64 = 256 << 10;
const UNREADABLE_JSON: &str = "no se pudo leer como JSON (quizá tiene comentarios)";
const NOT_TEXT: &str = "no es texto o tiene marcas de WinOSRust rotas";
const LINKED: &str = "es un enlace a otro archivo";
const LARGE: &str = "pesa más de 256 KB";

pub trait Settings {
    fn read(&self, hive: Hive, key: &str, name: &str) -> io::Result<Option<String>>;
    fn write(
        &mut self,
        hive: Hive,
        key: &str,
        name: &str,
        kind: RegType,
        value: &str,
    ) -> io::Result<()>;
    fn subkeys(&self, hive: Hive, key: &str) -> io::Result<Vec<String>>;
    fn env_changed(&mut self);
    fn delete(&mut self, hive: Hive, key: &str, name: &str) -> io::Result<()>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserDirs {
    pub roots: Roots,
    pub elevated: bool,
}

#[derive(Clone, Copy)]
enum Encoding {
    Utf8,
    Utf8Bom,
    Utf16,
}

fn decode(bytes: &[u8]) -> Option<(String, Encoding)> {
    if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return String::from_utf8(rest.to_vec())
            .ok()
            .map(|t| (t, Encoding::Utf8Bom));
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        let (units, odd) = rest.as_chunks::<2>();
        if !odd.is_empty() {
            return None;
        }
        let units: Vec<u16> = units.iter().map(|c| u16::from_le_bytes(*c)).collect();
        return String::from_utf16(&units)
            .ok()
            .map(|t| (t, Encoding::Utf16));
    }
    String::from_utf8(bytes.to_vec())
        .ok()
        .filter(|t| !t.contains('\0'))
        .map(|t| (t, Encoding::Utf8))
}

fn encode(text: &str, encoding: Encoding) -> Vec<u8> {
    match encoding {
        Encoding::Utf8 => text.as_bytes().to_vec(),
        Encoding::Utf8Bom => [&[0xEF, 0xBB, 0xBF][..], text.as_bytes()].concat(),
        Encoding::Utf16 => [0xFF, 0xFE]
            .into_iter()
            .chain(text.encode_utf16().flat_map(u16::to_le_bytes))
            .collect(),
    }
}

pub(crate) fn hive_name(hive: Hive) -> &'static str {
    match hive {
        Hive::Hklm => "HKLM",
        Hive::Hkcu => "HKCU",
    }
}

fn by_hand(path: &str, why: &str, mode: FileMode, json: &str, text: &str) -> String {
    match mode {
        FileMode::JsonMerge => {
            format!("{path}: {why}, y no se ha tocado. Hazlo a mano: añade {json}")
        }
        _ => format!(
            "{path}: {why}, y no se ha tocado. Hazlo a mano: añade al final estas líneas: {text}"
        ),
    }
}

type Wrote = (Option<(String, String)>, String);

fn unreadable(mode: FileMode) -> &'static str {
    match mode {
        FileMode::JsonMerge => UNREADABLE_JSON,
        _ => NOT_TEXT,
    }
}

impl<R: Runner> System<R> {
    pub(crate) fn config(
        &mut self,
        run: &str,
        step: &Step,
        item: &str,
        actions: &[Action],
    ) -> Outcome {
        let mut out = Outcome::new(StepStatus::AlreadyDone);
        let mut env = false;
        let mut failed = false;
        for action in actions {
            let target = self.target(step, item, action);
            let entry = |hive, key: &str, name: &str, value_type, before, value: &str| {
                UndoEntry::Registry {
                    run: run.to_owned(),
                    step: step.id.clone(),
                    hive,
                    key: key.to_owned(),
                    name: name.to_owned(),
                    value_type,
                    before,
                    after: Some(value.to_owned()),
                    owner: item.to_owned(),
                    target: target.clone(),
                }
            };
            let done = match action {
                Action::Registry {
                    hive,
                    key,
                    name,
                    value_type,
                    value,
                    overwrite,
                } => self
                    .set(*hive, key, name, *value_type, value, overwrite)
                    .map(|b| b.map(|before| entry(*hive, key, name, *value_type, before, value))),
                Action::Env { name, value } => {
                    let set = self.set(Hive::Hkcu, ENV_KEY, name, RegType::Sz, value, &[]);
                    env |= matches!(set, Ok(Some(_)));
                    set.map(|b| {
                        b.map(|before| entry(Hive::Hkcu, ENV_KEY, name, RegType::Sz, before, value))
                    })
                }
                Action::File {
                    path,
                    mode,
                    json,
                    text,
                } => self.file(path, *mode, json, text, item).map(|b| {
                    b.map(|(saved, written)| {
                        let (before, sha256) = saved.unzip();
                        UndoEntry::File {
                            run: run.to_owned(),
                            step: step.id.clone(),
                            path: path.clone(),
                            before,
                            sha256,
                            written: Some(written),
                            owner: item.to_owned(),
                            target: target.clone(),
                        }
                    })
                }),
                Action::Manual { .. } => Ok(None),
            };
            match done {
                Ok(Some(entry)) => out.undo.push(entry),
                Ok(None) => {}
                Err(text) => {
                    failed = true;
                    out.tail.push(text);
                }
            }
        }
        if env && let Some(settings) = self.settings.as_mut() {
            settings.env_changed();
        }
        out.status = if failed {
            StepStatus::Failed
        } else if out.undo.is_empty() {
            StepStatus::AlreadyDone
        } else {
            StepStatus::Ok
        };
        out
    }

    fn target(&self, step: &Step, item: &str, action: &Action) -> Option<String> {
        let app = self.catalog.apps.iter().find(|a| a.id == item)?;
        app.post_when
            .iter()
            .filter(|w| w.actions.contains(action))
            .flat_map(|w| w.any.iter())
            .find(|id| {
                step.deps
                    .iter()
                    .any(|d| d.split_once(':').is_some_and(|(_, dep)| dep == id.as_str()))
            })
            .cloned()
    }

    fn set(
        &mut self,
        hive: Hive,
        key: &str,
        name: &str,
        kind: RegType,
        value: &str,
        overwrite: &[String],
    ) -> Result<Option<Option<String>>, String> {
        let settings = self.settings.as_mut().ok_or(NO_SETTINGS)?;
        let place = format!(r"{}\{key}\{name}", hive_name(hive));
        let before = settings
            .read(hive, key, name)
            .map_err(|err| format!("No se pudo leer {place}: {err}"))?;
        if before.as_deref() == Some(value) {
            return Ok(None);
        }
        if let Some(old) = &before {
            if !overwrite.is_empty() && !overwrite.iter().any(|o| o.eq_ignore_ascii_case(old)) {
                return Ok(None);
            }
            if old.len() > VALUE_CAP {
                return Err(format!(
                    "{place} ya tiene un valor largo y no se ha tocado. Hazlo a mano: pon «{value}»."
                ));
            }
        }
        settings
            .write(hive, key, name, kind, value)
            .map_err(|err| format!("No se pudo escribir {place}: {err}"))?;
        Ok(Some(before))
    }

    fn file(
        &self,
        path: &str,
        mode: FileMode,
        json: &str,
        text: &str,
        item: &str,
    ) -> Result<Option<Wrote>, String> {
        let user = self.user.as_ref().ok_or(NO_USER)?;
        let full = expand(path, &user.roots)
            .ok_or_else(|| format!("La ruta {path} no es válida y no se ha tocado."))?;
        let manual = |why: &str| by_hand(path, why, mode, json, text);
        let meta = fs::symlink_metadata(&full).ok();
        if mode == FileMode::CreateIfMissing && meta.is_some() {
            return Ok(None);
        }
        if let Some(meta) = &meta {
            if reparse(meta) {
                return Err(manual(LINKED));
            }
            if meta.len() > FILE_CAP {
                return Err(manual(LARGE));
            }
        }
        let bytes = read_optional(&full, FILE_CAP)
            .map_err(|err| format!("No se pudo leer {path}: {err}"))?;
        let (current, encoding) = match &bytes {
            None => (None, Encoding::Utf8),
            Some(bytes) => match decode(bytes) {
                Some((current, encoding)) => (Some(current), encoding),
                None => return Err(manual(unreadable(mode))),
            },
        };
        let new = match mode {
            FileMode::CreateIfMissing => Some(text.to_owned()),
            FileMode::Block => block(current.as_deref().unwrap_or_default(), item, text),
            FileMode::JsonMerge => json_merge(current.as_deref(), json),
        }
        .ok_or_else(|| match current.as_deref().map(serde_json::from_str::<serde_json::Value>) {
            Some(Ok(_)) => format!(
                "{path} tiene una forma antigua o distinta de la que espera WinOSRust y no se ha cambiado nada. Hazlo a mano: cambia en el archivo los valores que ya existen para que queden como {json}; no añadas una segunda copia de esas claves."
            ),
            _ => manual(unreadable(mode)),
        })?;
        if current.as_deref() == Some(new.as_str()) {
            return Ok(None);
        }
        let saved = match &bytes {
            Some(bytes) => Some(
                self.backup(bytes)
                    .map_err(|err| format!("No se pudo guardar una copia de {path}: {err}"))?,
            ),
            None => None,
        };
        if fs::symlink_metadata(&full).is_ok_and(|m| reparse(&m)) {
            return Err(manual(LINKED));
        }
        let bytes = encode(&new, encoding);
        let written = match full.parent() {
            Some(dir) => fs::create_dir_all(dir),
            None => Ok(()),
        }
        .and_then(|()| write_atomic(&full, &bytes));
        written.map_err(|err| format!("No se pudo escribir {path}: {err}"))?;
        let mut sha = Sha256::default();
        sha.update(&bytes);
        Ok(Some((saved, hex(&sha.finish()))))
    }

    fn backup(&self, bytes: &[u8]) -> io::Result<(String, String)> {
        let mut sha = Sha256::default();
        sha.update(bytes);
        let hash = hex(&sha.finish());
        let file = folder(&self.work.join("backups"))?.join(format!("{hash}.bak"));
        if read_optional(&file, FILE_CAP)?.as_deref() != Some(bytes) {
            write_atomic(&file, bytes)?;
        }
        Ok((backup_name(&hash), hash))
    }
}
