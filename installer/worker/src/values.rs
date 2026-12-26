use std::ffi::OsStr;
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::ptr::null_mut;

use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, WIN32_ERROR};
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, REG_DWORD, REG_EXPAND_SZ, REG_SZ, REG_VALUE_TYPE,
    RRF_NOEXPAND, RRF_RT_ANY, RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW,
};
use winosrust_core::catalog::{Hive, RegType};

use crate::undo::Values;

pub struct WinValues;

fn wide(s: &str) -> Vec<u16> {
    OsStr::new(s)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

fn root(hive: Hive) -> HKEY {
    match hive {
        Hive::Hklm => HKEY_LOCAL_MACHINE,
        Hive::Hkcu => HKEY_CURRENT_USER,
    }
}

fn checked(rc: WIN32_ERROR) -> io::Result<()> {
    if rc == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(rc as i32))
    }
}

impl Values for WinValues {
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
            rc => checked(rc)?,
        }
        let mut data = vec![0u8; size as usize];
        checked(query(&mut kind, data.as_mut_ptr(), &mut size))?;
        data.truncate(size as usize);
        match kind {
            REG_DWORD if data.len() == 4 => Ok(Some(
                u32::from_le_bytes([data[0], data[1], data[2], data[3]]).to_string(),
            )),
            REG_SZ | REG_EXPAND_SZ => {
                let units: Vec<u16> = data
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|&c| u16::from_le_bytes(c))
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
        checked(unsafe {
            RegSetKeyValueW(
                root(hive),
                wide(key).as_ptr(),
                wide(name).as_ptr(),
                kind,
                data.as_ptr().cast(),
                data.len() as u32,
            )
        })
    }

    fn delete(&mut self, hive: Hive, key: &str, name: &str) -> io::Result<()> {
        match unsafe { RegDeleteKeyValueW(root(hive), wide(key).as_ptr(), wide(name).as_ptr()) } {
            ERROR_FILE_NOT_FOUND => Ok(()),
            rc => checked(rc),
        }
    }
}
