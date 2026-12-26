use std::io;
use std::ptr::null_mut;

use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_NO_MORE_ITEMS, ERROR_SUCCESS};
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, REG_DWORD, REG_EXPAND_SZ, REG_SZ,
    REG_VALUE_TYPE, RRF_NOEXPAND, RRF_RT_ANY, RegCloseKey, RegDeleteKeyValueW, RegEnumKeyExW,
    RegGetValueW, RegOpenKeyExW, RegSetKeyValueW,
};
use windows_sys::Win32::UI::Shell::{
    FOLDERID_Documents, FOLDERID_LocalAppData, FOLDERID_Profile, FOLDERID_RoamingAppData,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    HWND_BROADCAST, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_SETTINGCHANGE,
};

use winosrust_core::catalog::{Hive, RegType};
use winosrust_core::config::Roots;
use winosrust_core::state::ENV_KEY;

use crate::config::Settings;
use crate::windows::{known_folder, wide};

pub struct WinSettings;

fn root(hive: Hive) -> HKEY {
    match hive {
        Hive::Hklm => HKEY_LOCAL_MACHINE,
        Hive::Hkcu => HKEY_CURRENT_USER,
    }
}

fn os_error(rc: u32) -> io::Error {
    io::Error::from_raw_os_error(rc as i32)
}

impl Settings for WinSettings {
    fn read(&self, hive: Hive, key: &str, name: &str) -> io::Result<Option<String>> {
        let (key, name) = (wide(key), wide(name));
        let mut kind: REG_VALUE_TYPE = 0;
        let mut size = 0u32;
        let query = |kind: &mut REG_VALUE_TYPE, data: *mut u8, size: &mut u32| unsafe {
            RegGetValueW(
                root(hive),
                key.as_ptr(),
                name.as_ptr(),
                RRF_RT_ANY | RRF_NOEXPAND,
                kind,
                data.cast(),
                size,
            )
        };
        match query(&mut kind, null_mut(), &mut size) {
            ERROR_FILE_NOT_FOUND => return Ok(None),
            ERROR_SUCCESS => {}
            rc => return Err(os_error(rc)),
        }
        let mut data = vec![0u8; size as usize];
        let rc = query(&mut kind, data.as_mut_ptr(), &mut size);
        if rc != ERROR_SUCCESS {
            return Err(os_error(rc));
        }
        data.truncate(size as usize);
        match kind {
            REG_DWORD if data.len() == 4 => Ok(Some(
                u32::from_le_bytes([data[0], data[1], data[2], data[3]]).to_string(),
            )),
            REG_SZ | REG_EXPAND_SZ => {
                let (units, _) = data.as_chunks::<2>();
                let units: Vec<u16> = units
                    .iter()
                    .map(|c| u16::from_le_bytes(*c))
                    .take_while(|&u| u != 0)
                    .collect();
                Ok(Some(String::from_utf16_lossy(&units)))
            }
            other => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("el valor tiene un tipo inesperado ({other})"),
            )),
        }
    }

    fn write(
        &mut self,
        hive: Hive,
        key: &str,
        name: &str,
        kind: RegType,
        value: &str,
    ) -> io::Result<()> {
        let (data, kind): (Vec<u8>, u32) = match kind {
            RegType::Sz => (
                wide(value).into_iter().flat_map(u16::to_le_bytes).collect(),
                REG_SZ,
            ),
            RegType::Dword => {
                let number: u32 = value
                    .parse()
                    .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "no es un DWORD"))?;
                (number.to_le_bytes().to_vec(), REG_DWORD)
            }
        };
        let rc = unsafe {
            RegSetKeyValueW(
                root(hive),
                wide(key).as_ptr(),
                wide(name).as_ptr(),
                kind,
                data.as_ptr().cast(),
                data.len() as u32,
            )
        };
        if rc == ERROR_SUCCESS {
            Ok(())
        } else {
            Err(os_error(rc))
        }
    }

    fn subkeys(&self, hive: Hive, key: &str) -> io::Result<Vec<String>> {
        let mut handle: HKEY = null_mut();
        match unsafe { RegOpenKeyExW(root(hive), wide(key).as_ptr(), 0, KEY_READ, &mut handle) } {
            ERROR_FILE_NOT_FOUND => return Ok(Vec::new()),
            ERROR_SUCCESS => {}
            rc => return Err(os_error(rc)),
        }
        let mut names = Vec::new();
        let mut buf = [0u16; 256];
        let result = loop {
            let mut len = buf.len() as u32;
            let rc = unsafe {
                RegEnumKeyExW(
                    handle,
                    names.len() as u32,
                    buf.as_mut_ptr(),
                    &mut len,
                    null_mut(),
                    null_mut(),
                    null_mut(),
                    null_mut(),
                )
            };
            match rc {
                ERROR_SUCCESS => names.push(String::from_utf16_lossy(&buf[..len as usize])),
                ERROR_NO_MORE_ITEMS => break Ok(names),
                rc => break Err(os_error(rc)),
            }
        };
        unsafe { RegCloseKey(handle) };
        result
    }

    fn delete(&mut self, hive: Hive, key: &str, name: &str) -> io::Result<()> {
        match unsafe { RegDeleteKeyValueW(root(hive), wide(key).as_ptr(), wide(name).as_ptr()) } {
            ERROR_SUCCESS | ERROR_FILE_NOT_FOUND => Ok(()),
            rc => Err(os_error(rc)),
        }
    }

    fn env_changed(&mut self) {
        let what = wide(ENV_KEY);
        unsafe {
            SendMessageTimeoutW(
                HWND_BROADCAST,
                WM_SETTINGCHANGE,
                0,
                what.as_ptr() as isize,
                SMTO_ABORTIFHUNG,
                5000,
                null_mut(),
            )
        };
    }
}

pub fn user_roots() -> io::Result<Roots> {
    Ok(Roots {
        appdata: known_folder(&FOLDERID_RoamingAppData)?,
        local_appdata: known_folder(&FOLDERID_LocalAppData)?,
        profile: known_folder(&FOLDERID_Profile)?,
        documents: known_folder(&FOLDERID_Documents)?,
    })
}
