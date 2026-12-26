use std::ffi::{OsStr, OsString, c_void};
use std::fs::{self, File};
use std::io;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::fs::MetadataExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle};
use std::path::{Path, PathBuf};
use std::process::{Child, ExitCode};
use std::ptr::{null, null_mut};
use std::time::Duration;

use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{
    CM_Get_DevNode_Status, CR_SUCCESS, DIGCF_ALLCLASSES, DIGCF_PRESENT, DN_HAS_PROBLEM, HDEVINFO,
    SETUP_DI_REGISTRY_PROPERTY, SP_DEVINFO_DATA, SPDRP_CLASS, SPDRP_COMPATIBLEIDS,
    SPDRP_DEVICEDESC, SPDRP_FRIENDLYNAME, SPDRP_HARDWAREID, SetupDiDestroyDeviceInfoList,
    SetupDiEnumDeviceInfo, SetupDiGetClassDevsW, SetupDiGetDevicePropertyW,
    SetupDiGetDeviceRegistryPropertyW,
};
use windows_sys::Win32::Devices::Properties::{
    DEVPKEY_Device_DriverDate, DEVPKEY_Device_DriverVersion, DEVPROP_TYPE_FILETIME,
    DEVPROP_TYPE_STRING,
};
use windows_sys::Win32::Foundation::{
    CloseHandle, DEVPROPKEY, ERROR_ACCESS_DENIED, ERROR_ALREADY_EXISTS, ERROR_CANCELLED,
    ERROR_FILE_NOT_FOUND, ERROR_INSUFFICIENT_BUFFER, ERROR_NO_MORE_ITEMS, ERROR_SUCCESS,
    GENERIC_READ, GENERIC_WRITE, GetLastError, HANDLE, INVALID_HANDLE_VALUE, LocalFree,
    STILL_ACTIVE, WAIT_TIMEOUT,
};
use windows_sys::Win32::Security::Authorization::{
    ConvertSecurityDescriptorToStringSecurityDescriptorW, ConvertSidToStringSidW,
    ConvertStringSecurityDescriptorToSecurityDescriptorW, GetSecurityInfo, SDDL_REVISION_1,
    SE_FILE_OBJECT, SetSecurityInfo,
};
use windows_sys::Win32::Security::{
    ACL, DACL_SECURITY_INFORMATION, GetSecurityDescriptorControl, GetSecurityDescriptorDacl,
    GetTokenInformation, IsWellKnownSid, LookupAccountSidW, OWNER_SECURITY_INFORMATION,
    PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID, SE_DACL_PROTECTED,
    SECURITY_ATTRIBUTES, SID_NAME_USE, TOKEN_ELEVATION, TOKEN_INFORMATION_CLASS, TOKEN_QUERY,
    TOKEN_USER, TokenElevation, TokenUser, WinBuiltinAdministratorsSid, WinLocalSystemSid,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateDirectoryW, CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_ATTRIBUTE_REPARSE_POINT,
    FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_NAME_NORMALIZED,
    FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
    GetFinalPathNameByHandleW, MOVEFILE_DELAY_UNTIL_REBOOT, MoveFileExW, OPEN_ALWAYS,
    OPEN_EXISTING, READ_CONTROL, VOLUME_NAME_DOS, WRITE_DAC,
};
use windows_sys::Win32::Storage::Packaging::Appx::{
    FindPackagesByPackageFamily, GetPackagePathByFullName, PACKAGE_FILTER_HEAD,
};
use windows_sys::Win32::System::Com::CoTaskMemFree;
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
    SetInformationJobObject, TerminateJobObject,
};
use windows_sys::Win32::System::LibraryLoader::{
    LOAD_LIBRARY_SEARCH_SYSTEM32, SetDefaultDllDirectories,
};
use windows_sys::Win32::System::Registry::{
    HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, REG_SZ, RRF_RT_REG_DWORD, RRF_RT_REG_SZ,
    RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW,
};
use windows_sys::Win32::System::SystemInformation::GetSystemWindowsDirectoryW;
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, GetExitCodeProcess, INFINITE, OpenProcess, OpenProcessToken,
    PROCESS_QUERY_LIMITED_INFORMATION, WaitForSingleObject,
};
use windows_sys::Win32::System::WindowsProgramming::{GetComputerNameW, GetUserNameW};
use windows_sys::Win32::UI::Shell::{
    FOLDERID_CommonPrograms, FOLDERID_CommonStartup, FOLDERID_Documents, FOLDERID_Fonts,
    FOLDERID_LocalAppData, FOLDERID_Profile, FOLDERID_ProgramData, FOLDERID_ProgramFiles,
    FOLDERID_ProgramFilesCommon, FOLDERID_ProgramFilesCommonX86, FOLDERID_ProgramFilesX86,
    FOLDERID_Public, FOLDERID_RoamingAppData, KF_FLAG_DEFAULT, SEE_MASK_FLAG_NO_UI,
    SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, SHGetKnownFolderPath,
    ShellExecuteExW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    MB_ICONERROR, MB_ICONINFORMATION, MB_OK, MessageBoxW, SW_HIDE,
};
use windows_sys::core::{GUID, PWSTR};

use winosrust_core::args::{SystemRoot, WinPath};
use winosrust_core::catalog::Catalog;
use winosrust_core::cli::WorkerTask;
use winosrust_core::hw::{
    Detected, Device, PnpDevice, adapters, devices, filetime_date, multi_sz, vendors_of,
};
use winosrust_core::plan::Process;
use winosrust_core::rules::Env;
use winosrust_core::task::{RUN_KEY, RUN_VALUE};

use crate::WorkerError;
use crate::files::{ERROR, empty_dir, ensure_dir, lock_path, note_error, now, plain, run_id};
use crate::install::{EXE, Install, Removal, Removed, same_bytes, uninstall_self};
use crate::installers::Dirs;
use crate::lock::Lock;
use crate::process::{Folders, ProcessRunner, clean_env};
use crate::registry::WinSettings;
use crate::resume::{Target, after_run, remove_task};
use crate::system::{FAMILY, System, TAIL, pick_winget};
use crate::undo::{Undoer, undo_machine_with};
use crate::worker::{self, Config};

const MACHINE_SDDL: &str = "O:BAG:BAD:P(A;OICI;FA;;;BA)(A;OICI;FA;;;SY)(A;OICI;0x1200a9;;;BU)";
const LOCK_SDDL: &str = "O:BAG:BAD:P(A;;FA;;;BA)(A;;FA;;;SY)";
const MICROSOFT: &str = "_8wekyb3d8bbwe";
const TEMP: &str = "temp";
const UNDO_WORK: &str = "undo-run";
pub const UNDO_PARTIAL: u8 = 6;
const BOOT_KEY: &str =
    r"SYSTEM\CurrentControlSet\Control\Session Manager\Memory Management\PrefetchParameters";

pub(crate) fn wide(s: impl AsRef<OsStr>) -> Vec<u16> {
    s.as_ref().encode_wide().chain(std::iter::once(0)).collect()
}

unsafe fn from_wide_ptr(p: *const u16) -> String {
    if p.is_null() {
        return String::new();
    }
    let mut len = 0;
    while unsafe { *p.add(len) } != 0 {
        len += 1;
    }
    String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(p, len) })
}

fn until_nul(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

pub fn restrict_dll_search() {
    unsafe { SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32) };
}

pub(crate) fn known_folder(id: &GUID) -> io::Result<PathBuf> {
    let mut out: PWSTR = null_mut();
    let hr = unsafe { SHGetKnownFolderPath(id, KF_FLAG_DEFAULT as u32, null_mut(), &mut out) };
    let result = if hr >= 0 && !out.is_null() {
        let mut len = 0;
        while unsafe { *out.add(len) } != 0 {
            len += 1;
        }
        let path = unsafe { std::slice::from_raw_parts(out, len) };
        Ok(PathBuf::from(OsString::from_wide(path)))
    } else {
        Err(io::Error::from_raw_os_error(hr))
    };
    unsafe { CoTaskMemFree(out as *const c_void) };
    result
}

pub fn program_data() -> io::Result<PathBuf> {
    known_folder(&FOLDERID_ProgramData)
}

pub fn program_files() -> io::Result<PathBuf> {
    known_folder(&FOLDERID_ProgramFiles)
}

pub fn local_app_data() -> io::Result<PathBuf> {
    known_folder(&FOLDERID_LocalAppData)
}

pub fn documents() -> io::Result<PathBuf> {
    known_folder(&FOLDERID_Documents)
}

pub fn system_root() -> io::Result<SystemRoot> {
    let mut buf = [0u16; 512];
    let n = unsafe { GetSystemWindowsDirectoryW(buf.as_mut_ptr(), buf.len() as u32) } as usize;
    if n == 0 || n >= buf.len() {
        return Err(io::Error::last_os_error());
    }
    SystemRoot::new(&String::from_utf16_lossy(&buf[..n])).map_err(io::Error::other)
}

pub fn boot_id() -> io::Result<String> {
    let key = wide(BOOT_KEY);
    let name = wide("BootId");
    let mut value = 0u32;
    let mut size = size_of::<u32>() as u32;
    let rc = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_DWORD,
            null_mut(),
            (&mut value as *mut u32).cast(),
            &mut size,
        )
    };
    if rc == ERROR_SUCCESS {
        Ok(format!("boot-{value}"))
    } else {
        Err(io::Error::from_raw_os_error(rc as i32))
    }
}

pub fn final_path(file: &File) -> io::Result<PathBuf> {
    let handle = file.as_raw_handle();
    let flags = FILE_NAME_NORMALIZED | VOLUME_NAME_DOS;
    let mut buf = vec![0u16; 512];
    loop {
        let n =
            unsafe { GetFinalPathNameByHandleW(handle, buf.as_mut_ptr(), buf.len() as u32, flags) }
                as usize;
        if n == 0 {
            return Err(io::Error::last_os_error());
        }
        if n < buf.len() {
            let text = String::from_utf16_lossy(&buf[..n]);
            let text = match text.strip_prefix(r"\\?\UNC\") {
                Some(rest) => format!(r"\\{rest}"),
                None => text.strip_prefix(r"\\?\").unwrap_or(&text).to_owned(),
            };
            return Ok(PathBuf::from(text));
        }
        buf.resize(n + 1, 0);
    }
}

struct Local(*mut c_void);

impl Drop for Local {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { LocalFree(self.0) };
        }
    }
}

struct Descriptor(Local);

impl Descriptor {
    fn new(sddl: &str) -> io::Result<Descriptor> {
        let text = wide(sddl);
        let mut sd: PSECURITY_DESCRIPTOR = null_mut();
        let converted = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                text.as_ptr(),
                SDDL_REVISION_1,
                &mut sd,
                null_mut(),
            )
        };
        if converted == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Descriptor(Local(sd)))
    }

    fn attributes(&self) -> SECURITY_ATTRIBUTES {
        SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: self.0.0,
            bInheritHandle: 0,
        }
    }

    fn dacl(&self) -> io::Result<*mut ACL> {
        let (mut present, mut defaulted) = (0, 0);
        let mut dacl: *mut ACL = null_mut();
        let ok =
            unsafe { GetSecurityDescriptorDacl(self.0.0, &mut present, &mut dacl, &mut defaulted) };
        if ok == 0 || present == 0 || dacl.is_null() {
            return Err(io::Error::other("the security descriptor has no DACL"));
        }
        Ok(dacl)
    }
}

fn aces(sd: PSECURITY_DESCRIPTOR) -> io::Result<String> {
    let mut out: PWSTR = null_mut();
    let ok = unsafe {
        ConvertSecurityDescriptorToStringSecurityDescriptorW(
            sd,
            SDDL_REVISION_1,
            DACL_SECURITY_INFORMATION,
            &mut out,
            null_mut(),
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    let text = unsafe { from_wide_ptr(out) };
    drop(Local(out.cast()));
    Ok(text
        .find('(')
        .map_or_else(String::new, |at| text[at..].to_owned()))
}

fn open_handle(
    path: &Path,
    access: u32,
    attrs: Option<&SECURITY_ATTRIBUTES>,
    disposition: u32,
    flags: u32,
) -> io::Result<File> {
    let name = wide(path);
    let handle = unsafe {
        CreateFileW(
            name.as_ptr(),
            access,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            attrs.map_or(null(), |a| a as *const SECURITY_ATTRIBUTES),
            disposition,
            flags | FILE_FLAG_OPEN_REPARSE_POINT,
            null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    Ok(unsafe { File::from_raw_handle(handle) })
}

fn reparse(file: &File) -> io::Result<bool> {
    Ok(file.metadata()?.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0)
}

fn trusted(dir: &Path, expected: &Descriptor) -> io::Result<bool> {
    let file = open_handle(
        dir,
        READ_CONTROL | FILE_READ_ATTRIBUTES,
        None,
        OPEN_EXISTING,
        FILE_FLAG_BACKUP_SEMANTICS,
    )?;
    if reparse(&file)? || !file.metadata()?.is_dir() {
        return Ok(false);
    }
    let mut owner: PSID = null_mut();
    let mut sd: PSECURITY_DESCRIPTOR = null_mut();
    let rc = unsafe {
        GetSecurityInfo(
            file.as_raw_handle(),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
            &mut owner,
            null_mut(),
            null_mut(),
            null_mut(),
            &mut sd,
        )
    };
    if rc != ERROR_SUCCESS {
        return Err(io::Error::from_raw_os_error(rc as i32));
    }
    let found = Local(sd);
    let admin = !owner.is_null()
        && unsafe {
            IsWellKnownSid(owner, WinBuiltinAdministratorsSid) != 0
                || IsWellKnownSid(owner, WinLocalSystemSid) != 0
        };
    let (mut control, mut revision) = (0u16, 0u32);
    let read = unsafe { GetSecurityDescriptorControl(found.0, &mut control, &mut revision) };
    let protected = read != 0 && control & SE_DACL_PROTECTED != 0;
    Ok(admin && protected && aces(found.0)? == aces(expected.0.0)?)
}

fn create_dir(dir: &Path, sd: &Descriptor) -> io::Result<()> {
    let path = wide(dir);
    let attrs = sd.attributes();
    if unsafe { CreateDirectoryW(path.as_ptr(), &attrs) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

pub fn machine_trusted(dir: &Path) -> io::Result<bool> {
    trusted(dir, &Descriptor::new(MACHINE_SDDL)?)
}

pub fn secure_machine_dir(dir: &Path) -> io::Result<()> {
    let sd = Descriptor::new(MACHINE_SDDL)?;
    match create_dir(dir, &sd) {
        Ok(()) => return Ok(()),
        Err(err) if err.raw_os_error() == Some(ERROR_ALREADY_EXISTS as i32) => {}
        Err(err) => return Err(err),
    }
    if trusted(dir, &sd)? {
        return Ok(());
    }
    let mut aside = dir.as_os_str().to_owned();
    aside.push(format!(".old-{}", now()));
    fs::rename(dir, aside)?;
    create_dir(dir, &sd)
}

pub fn open_lock(path: &Path) -> io::Result<File> {
    match plain(path) {
        Err(err) if err.kind() != io::ErrorKind::NotFound => return Err(err),
        _ => {}
    }
    let sd = Descriptor::new(LOCK_SDDL)?;
    let attrs = sd.attributes();
    let file = open_handle(
        path,
        GENERIC_READ | GENERIC_WRITE | WRITE_DAC,
        Some(&attrs),
        OPEN_ALWAYS,
        FILE_ATTRIBUTE_NORMAL,
    )?;
    if reparse(&file)? {
        return Err(io::Error::other(format!(
            "{} is a reparse point",
            path.display()
        )));
    }
    let rc = unsafe {
        SetSecurityInfo(
            file.as_raw_handle(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
            null_mut(),
            null_mut(),
            sd.dacl()?,
            null(),
        )
    };
    if rc != ERROR_SUCCESS {
        return Err(io::Error::from_raw_os_error(rc as i32));
    }
    Ok(file)
}

pub struct Job(HANDLE);

impl Job {
    pub fn new(kill_on_close: bool) -> io::Result<Job> {
        let handle = unsafe { CreateJobObjectW(null(), null()) };
        if handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        let job = Job(handle);
        if kill_on_close {
            let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let ok = unsafe {
                SetInformationJobObject(
                    job.0,
                    JobObjectExtendedLimitInformation,
                    (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                    size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                )
            };
            if ok == 0 {
                return Err(io::Error::last_os_error());
            }
        }
        Ok(job)
    }

    pub fn assign(&self, child: &Child) -> io::Result<()> {
        if unsafe { AssignProcessToJobObject(self.0, child.as_raw_handle()) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    pub fn terminate(&self) {
        unsafe { TerminateJobObject(self.0, 1) };
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

fn packages(family: &str) -> Vec<String> {
    let family = wide(family);
    let (mut count, mut len) = (0u32, 0u32);
    let rc = unsafe {
        FindPackagesByPackageFamily(
            family.as_ptr(),
            PACKAGE_FILTER_HEAD,
            &mut count,
            null_mut(),
            &mut len,
            null_mut(),
            null_mut(),
        )
    };
    if rc != ERROR_INSUFFICIENT_BUFFER || count == 0 {
        return Vec::new();
    }
    let mut names: Vec<PWSTR> = vec![null_mut(); count as usize];
    let mut buf = vec![0u16; len as usize];
    let rc = unsafe {
        FindPackagesByPackageFamily(
            family.as_ptr(),
            PACKAGE_FILTER_HEAD,
            &mut count,
            names.as_mut_ptr(),
            &mut len,
            buf.as_mut_ptr(),
            null_mut(),
        )
    };
    if rc != ERROR_SUCCESS {
        return Vec::new();
    }
    names
        .iter()
        .take(count as usize)
        .map(|p| unsafe { from_wide_ptr(*p) })
        .collect()
}

fn package_path(full_name: &str) -> Option<String> {
    let name = wide(full_name);
    let mut len = 0u32;
    let rc = unsafe { GetPackagePathByFullName(name.as_ptr(), &mut len, null_mut()) };
    if rc != ERROR_INSUFFICIENT_BUFFER || len == 0 {
        return None;
    }
    let mut buf = vec![0u16; len as usize];
    let rc = unsafe { GetPackagePathByFullName(name.as_ptr(), &mut len, buf.as_mut_ptr()) };
    (rc == ERROR_SUCCESS).then(|| unsafe { from_wide_ptr(buf.as_ptr()) })
}

pub fn winget_path(program_files: &Path) -> Option<WinPath> {
    let found: Vec<(String, String)> = packages(FAMILY)
        .into_iter()
        .filter_map(|name| {
            let dir = package_path(&name)?;
            Some((name, dir))
        })
        .collect();
    pick_winget(&found, program_files.to_str()?)
}

const CPU_KEY: &str = r"HARDWARE\DESCRIPTION\System\CentralProcessor\0";

fn device_bytes(
    set: HDEVINFO,
    info: &SP_DEVINFO_DATA,
    property: SETUP_DI_REGISTRY_PROPERTY,
) -> Option<Vec<u16>> {
    let mut size = 0u32;
    unsafe {
        SetupDiGetDeviceRegistryPropertyW(set, info, property, null_mut(), null_mut(), 0, &mut size)
    };
    if size == 0 {
        return None;
    }
    let mut buf = vec![0u16; (size as usize).div_ceil(2) + 2];
    let ok = unsafe {
        SetupDiGetDeviceRegistryPropertyW(
            set,
            info,
            property,
            null_mut(),
            buf.as_mut_ptr().cast(),
            (buf.len() * 2) as u32,
            null_mut(),
        )
    };
    (ok != 0).then_some(buf)
}

fn device_text(
    set: HDEVINFO,
    info: &SP_DEVINFO_DATA,
    property: SETUP_DI_REGISTRY_PROPERTY,
) -> Option<String> {
    device_bytes(set, info, property)
        .map(|buf| until_nul(&buf))
        .filter(|text| !text.trim().is_empty())
}

fn device_list(
    set: HDEVINFO,
    info: &SP_DEVINFO_DATA,
    property: SETUP_DI_REGISTRY_PROPERTY,
) -> Vec<String> {
    device_bytes(set, info, property)
        .map(|buf| multi_sz(&buf))
        .unwrap_or_default()
}

fn device_property(
    set: HDEVINFO,
    info: &SP_DEVINFO_DATA,
    key: &DEVPROPKEY,
    want: u32,
) -> Option<Vec<u8>> {
    let (mut kind, mut size) = (0u32, 0u32);
    unsafe { SetupDiGetDevicePropertyW(set, info, key, &mut kind, null_mut(), 0, &mut size, 0) };
    if size == 0 {
        return None;
    }
    let mut buf = vec![0u8; size as usize];
    let ok = unsafe {
        SetupDiGetDevicePropertyW(
            set,
            info,
            key,
            &mut kind,
            buf.as_mut_ptr(),
            size,
            null_mut(),
            0,
        )
    };
    (ok != 0 && kind == want).then_some(buf)
}

fn driver_date(set: HDEVINFO, info: &SP_DEVINFO_DATA) -> String {
    device_property(set, info, &DEVPKEY_Device_DriverDate, DEVPROP_TYPE_FILETIME)
        .and_then(|buf| Some(u64::from_le_bytes(buf.get(..8)?.try_into().ok()?)))
        .map(filetime_date)
        .unwrap_or_default()
}

fn driver_version(set: HDEVINFO, info: &SP_DEVINFO_DATA) -> String {
    device_property(
        set,
        info,
        &DEVPKEY_Device_DriverVersion,
        DEVPROP_TYPE_STRING,
    )
    .map(|buf| {
        let wide: Vec<u16> = buf
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes(*c))
            .collect();
        until_nul(&wide)
    })
    .unwrap_or_default()
}

fn problem(info: &SP_DEVINFO_DATA) -> Option<u32> {
    let (mut status, mut code) = (0u32, 0u32);
    let rc = unsafe { CM_Get_DevNode_Status(&mut status, &mut code, info.DevInst, 0) };
    (rc == CR_SUCCESS && status & DN_HAS_PROBLEM != 0).then_some(code)
}

pub fn pnp_devices() -> io::Result<Vec<PnpDevice>> {
    let set = unsafe {
        SetupDiGetClassDevsW(null(), null(), null_mut(), DIGCF_ALLCLASSES | DIGCF_PRESENT)
    };
    if set == -1 {
        return Err(io::Error::last_os_error());
    }
    let mut found = Vec::new();
    let mut failed = None;
    for index in 0u32.. {
        let mut info = SP_DEVINFO_DATA {
            cbSize: size_of::<SP_DEVINFO_DATA>() as u32,
            ..Default::default()
        };
        if unsafe { SetupDiEnumDeviceInfo(set, index, &mut info) } == 0 {
            let err = io::Error::last_os_error();
            if err.raw_os_error() != Some(ERROR_NO_MORE_ITEMS as i32) {
                failed = Some(err);
            }
            break;
        }
        found.push(PnpDevice {
            name: device_text(set, &info, SPDRP_FRIENDLYNAME)
                .or_else(|| device_text(set, &info, SPDRP_DEVICEDESC))
                .unwrap_or_default(),
            class: device_text(set, &info, SPDRP_CLASS).unwrap_or_default(),
            hardware: device_list(set, &info, SPDRP_HARDWAREID),
            compatible: device_list(set, &info, SPDRP_COMPATIBLEIDS),
            problem: problem(&info),
            date: driver_date(set, &info),
            version: driver_version(set, &info),
        });
    }
    unsafe { SetupDiDestroyDeviceInfoList(set) };
    failed.map_or(Ok(found), Err)
}

fn machine_text(key: &str, name: &str) -> Option<String> {
    let key = wide(key);
    let name = wide(name);
    let mut buf = [0u16; 256];
    let mut size = size_of_val(&buf) as u32;
    let rc = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_SZ,
            null_mut(),
            buf.as_mut_ptr().cast(),
            &mut size,
        )
    };
    (rc == ERROR_SUCCESS).then(|| until_nul(&buf))
}

pub fn hardware() -> (Vec<Device>, Vec<PnpDevice>, Option<String>) {
    let cpu =
        machine_text(CPU_KEY, "VendorIdentifier").zip(machine_text(CPU_KEY, "ProcessorNameString"));
    let (pnp, error) = match pnp_devices() {
        Ok(pnp) => (pnp, None),
        Err(err) => (
            Vec::new(),
            Some(format!("No se pudo leer el hardware: {err}")),
        ),
    };
    (devices(&adapters(&pnp), cpu), pnp, error)
}

pub fn detect(catalog: &Catalog) -> Detected {
    let (found, pnp, error) = hardware();
    let appx = catalog
        .roles
        .iter()
        .filter_map(|r| r.fallback.as_ref()?.appx.clone())
        .filter(|name| !packages(&format!("{name}{MICROSOFT}")).is_empty())
        .collect();
    let env = Env {
        vendors: vendors_of(&found, &pnp),
        appx,
    };
    Detected {
        devices: found,
        pnp,
        env,
        error,
    }
}

pub fn detect_env(catalog: &Catalog) -> Env {
    detect(catalog).env
}

#[derive(Debug)]
pub enum LaunchError {
    Denied,
    Failed(io::Error),
}

pub struct Elevated {
    process: HANDLE,
}

unsafe impl Send for Elevated {}
unsafe impl Sync for Elevated {}

impl Elevated {
    pub fn alive(&self) -> bool {
        unsafe { WaitForSingleObject(self.process, 0) == WAIT_TIMEOUT }
    }

    pub fn wait(&self) -> Option<u32> {
        let mut code = 0u32;
        unsafe {
            WaitForSingleObject(self.process, INFINITE);
            (GetExitCodeProcess(self.process, &mut code) != 0).then_some(code)
        }
    }
}

impl Drop for Elevated {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.process) };
    }
}

pub fn launch_worker(selection: &WinPath) -> Result<Elevated, LaunchError> {
    launch_elevated(&format!("--worker \"{}\"", selection.as_str()))
}

pub fn launch_undo() -> Result<Elevated, LaunchError> {
    launch_elevated("--worker --undo")
}

fn launch_elevated(params: &str) -> Result<Elevated, LaunchError> {
    let exe = std::env::current_exe().map_err(LaunchError::Failed)?;
    let verb = wide("runas");
    let file = wide(&exe);
    let params = wide(params);
    let mut info: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
    info.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
    info.fMask = SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI;
    info.lpVerb = verb.as_ptr();
    info.lpFile = file.as_ptr();
    info.lpParameters = params.as_ptr();
    info.lpDirectory = null();
    info.nShow = SW_HIDE;
    if unsafe { ShellExecuteExW(&mut info) } == 0 {
        let err = unsafe { GetLastError() };
        return Err(if err == ERROR_CANCELLED {
            LaunchError::Denied
        } else {
            LaunchError::Failed(io::Error::from_raw_os_error(err as i32))
        });
    }
    if info.hProcess.is_null() {
        return Err(LaunchError::Failed(io::Error::other(
            "no worker process handle",
        )));
    }
    Ok(Elevated {
        process: info.hProcess,
    })
}

fn machine_dir() -> io::Result<PathBuf> {
    let machine = program_data()?.join("WinOSRust");
    secure_machine_dir(&machine)?;
    Ok(machine)
}

fn text(path: PathBuf) -> io::Result<String> {
    path.into_os_string().into_string().map_err(|p| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{} is not valid Unicode", p.display()),
        )
    })
}

fn named(call: impl Fn(PWSTR, *mut u32) -> i32) -> io::Result<String> {
    let mut buf = [0u16; 512];
    let mut len = buf.len() as u32;
    if call(buf.as_mut_ptr(), &mut len) == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(until_nul(&buf))
}

fn token_query(class: TOKEN_INFORMATION_CLASS, out: *mut c_void, size: u32) -> io::Result<()> {
    let mut token: HANDLE = null_mut();
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let mut len = 0u32;
    let ok = unsafe { GetTokenInformation(token, class, out, size, &mut len) };
    let err = io::Error::last_os_error();
    unsafe { CloseHandle(token) };
    if ok == 0 {
        return Err(err);
    }
    Ok(())
}

fn token_info(class: TOKEN_INFORMATION_CLASS) -> io::Result<Vec<u64>> {
    let mut buf = vec![0u64; 64];
    token_query(
        class,
        buf.as_mut_ptr().cast(),
        (buf.len() * size_of::<u64>()) as u32,
    )?;
    Ok(buf)
}

pub fn elevated() -> io::Result<bool> {
    let mut info = TOKEN_ELEVATION { TokenIsElevated: 0 };
    token_query(
        TokenElevation,
        (&raw mut info).cast(),
        size_of::<TOKEN_ELEVATION>() as u32,
    )?;
    Ok(info.TokenIsElevated != 0)
}

fn user_domain() -> io::Result<String> {
    let buf = token_info(TokenUser)?;
    let user = unsafe { &*buf.as_ptr().cast::<TOKEN_USER>() };
    let mut name = [0u16; 256];
    let mut domain = [0u16; 256];
    let (mut name_len, mut domain_len) = (name.len() as u32, domain.len() as u32);
    let mut kind: SID_NAME_USE = 0;
    let ok = unsafe {
        LookupAccountSidW(
            null(),
            user.User.Sid,
            name.as_mut_ptr(),
            &mut name_len,
            domain.as_mut_ptr(),
            &mut domain_len,
            &mut kind,
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(until_nul(&domain))
}

fn worker_env(root: &SystemRoot, machine: &Path) -> io::Result<Vec<(String, String)>> {
    let temp = machine.join(TEMP);
    ensure_dir(&temp)?;
    Ok(clean_env(&Folders {
        system_root: root.clone(),
        program_data: text(program_data()?)?,
        program_files: text(program_files()?)?,
        program_files_x86: text(known_folder(&FOLDERID_ProgramFilesX86)?)?,
        profile: text(known_folder(&FOLDERID_Profile)?)?,
        app_data: text(known_folder(&FOLDERID_RoamingAppData)?)?,
        local_app_data: text(local_app_data()?)?,
        temp: text(temp)?,
        common_files: text(known_folder(&FOLDERID_ProgramFilesCommon)?)?,
        common_files_x86: text(known_folder(&FOLDERID_ProgramFilesCommonX86)?)?,
        public: text(known_folder(&FOLDERID_Public)?)?,
        user_name: named(|buf, len| unsafe { GetUserNameW(buf, len) })?,
        user_domain: user_domain()?,
        computer_name: named(|buf, len| unsafe { GetComputerNameW(buf, len) })?,
    }))
}

pub fn install_dir() -> io::Result<PathBuf> {
    Ok(program_files()?.join("WinOSRust"))
}

pub fn installed_exe() -> io::Result<PathBuf> {
    Ok(install_dir()?.join(EXE))
}

fn install_target(held: bool) -> io::Result<Install> {
    Ok(Install {
        source: std::env::current_exe()?,
        dir: install_dir()?,
        shortcut: known_folder(&FOLDERID_CommonPrograms)?.join("WinOSRust.lnk"),
        version: env!("CARGO_PKG_VERSION").to_owned(),
        secure: secure_machine_dir,
        held,
    })
}

fn hold(path: &Path) -> io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(path)
}

pub fn user_sid() -> io::Result<String> {
    let buf = token_info(TokenUser)?;
    let user = unsafe { &*buf.as_ptr().cast::<TOKEN_USER>() };
    let mut out: PWSTR = null_mut();
    if unsafe { ConvertSidToStringSidW(user.User.Sid, &mut out) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let _free = Local(out.cast());
    Ok(unsafe { from_wide_ptr(out) })
}

fn win_path(path: &Path) -> io::Result<WinPath> {
    let text = text(path.to_path_buf())?;
    WinPath::new(&text).map_err(|err| io::Error::new(io::ErrorKind::InvalidInput, err.to_string()))
}

fn resume_target(selection: &Path) -> Result<Option<Target>, String> {
    let exe = installed_exe().map_err(|err| err.to_string())?;
    let running = std::env::current_exe().map_err(|err| err.to_string())?;
    let trusted = install_dir()
        .and_then(|dir| machine_trusted(&dir))
        .map_err(|err| err.to_string())?;
    if !exe.is_file() || !trusted {
        return Err(format!(
            "WinOSRust no está instalado en {}, así que no se reanuda solo después de reiniciar",
            exe.display()
        ));
    }
    if !same_bytes(&running, &exe).map_err(|err| err.to_string())? {
        return Err(format!(
            "{} no es este mismo WinOSRust, así que no se reanuda solo después de reiniciar",
            exe.display()
        ));
    }
    let resume = || -> io::Result<Target> {
        Ok(Target {
            exe: win_path(&exe)?,
            selection: win_path(selection)?,
            user: user_sid()?,
        })
    };
    resume().map(Some).map_err(|err| err.to_string())
}

pub fn worker_alive(pid: u32) -> bool {
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if process.is_null() {
        return unsafe { GetLastError() } == ERROR_ACCESS_DENIED;
    }
    let mut code = 0u32;
    let ok = unsafe { GetExitCodeProcess(process, &mut code) };
    unsafe { CloseHandle(process) };
    ok == 0 || code == STILL_ACTIVE as u32
}

pub fn set_resume_at_logon(value: Option<&str>) -> io::Result<()> {
    let key = wide(RUN_KEY);
    let name = wide(RUN_VALUE);
    let err = match value {
        Some(value) => {
            let data = wide(value);
            unsafe {
                RegSetKeyValueW(
                    HKEY_CURRENT_USER,
                    key.as_ptr(),
                    name.as_ptr(),
                    REG_SZ,
                    data.as_ptr().cast(),
                    (data.len() * size_of::<u16>()) as u32,
                )
            }
        }
        None => match unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr()) }
        {
            ERROR_FILE_NOT_FOUND => ERROR_SUCCESS,
            err => err,
        },
    };
    if err == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(err as i32))
    }
}

struct AtBoot;

impl Removal for AtBoot {
    fn rename(&mut self, from: &Path, to: &Path) -> io::Result<()> {
        fs::rename(from, to)
    }

    fn delete(&mut self, path: &Path) -> io::Result<()> {
        fs::remove_file(path)
    }

    fn later(&mut self, path: &Path) -> io::Result<()> {
        let name = wide(path);
        if unsafe { MoveFileExW(name.as_ptr(), null(), MOVEFILE_DELAY_UNTIL_REBOOT) } == 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }
}

const REMOVED_LATER: u8 = 7;

fn plain_runner(root: &SystemRoot, machine: &Path) -> io::Result<ProcessRunner> {
    Ok(ProcessRunner {
        tail: TAIL,
        dir: Some(PathBuf::from(root.as_str()).join("System32")),
        env: Some(worker_env(root, machine)?),
        kill_on_close: false,
    })
}

fn uninstall(machine: &Path) -> Result<Removed, String> {
    let _lock = Lock::acquire(&lock_path(machine)).map_err(|err| err.to_string())?;
    let root = system_root().map_err(|err| err.to_string())?;
    let install = install_target(true).map_err(|err| err.to_string())?;
    let mut runner = plain_runner(&root, machine).map_err(|err| err.to_string())?;
    uninstall_self(&mut runner, &root, &install, machine, &mut AtBoot)
}

fn tell(text: &str, failed: bool) {
    let body = wide(text);
    let title = wide("WinOSRust");
    let icon = if failed {
        MB_ICONERROR
    } else {
        MB_ICONINFORMATION
    };
    unsafe { MessageBoxW(null_mut(), body.as_ptr(), title.as_ptr(), MB_OK | icon) };
}

pub fn uninstall_main() -> ExitCode {
    let logon = set_resume_at_logon(None).err();
    let (text, code) = match launch_elevated("--worker --uninstall-self") {
        Ok(worker) => match worker.wait() {
            Some(0) => ("WinOSRust se ha desinstalado.".to_owned(), 0),
            Some(c) if c == u32::from(REMOVED_LATER) => (
                "WinOSRust se ha desinstalado. El exe estaba en uso: se borra al reiniciar."
                    .to_owned(),
                0,
            ),
            _ => (
                format!(
                    "No se pudo desinstalar WinOSRust. El motivo está en {}.",
                    program_data()
                        .map(|p| p.join("WinOSRust").join(ERROR).display().to_string())
                        .unwrap_or_else(|_| "el registro de errores".to_owned())
                ),
                1,
            ),
        },
        Err(LaunchError::Denied) => (
            "No se desinstaló: hace falta permiso de administrador.".to_owned(),
            4,
        ),
        Err(LaunchError::Failed(err)) => (
            format!("No se pudo pedir permiso de administrador: {err}"),
            1,
        ),
    };
    let text = match logon {
        Some(err) => format!("{text}\nNo se pudo quitar el inicio automático: {err}"),
        None => text,
    };
    tell(&text, code != 0);
    ExitCode::from(code)
}

fn apply(selection: &Path, held: bool, resume: bool) -> Result<worker::Report, WorkerError> {
    let machine = machine_dir()?;
    let setup = || -> Result<_, WorkerError> {
        let root = system_root()?;
        let clean = worker_env(&root, &machine)?;
        Ok((
            root,
            local_app_data()?.join("WinOSRust"),
            boot_id().map_err(WorkerError::Boot)?,
            clean,
        ))
    };
    let (root, user_root, boot, clean) = setup().inspect_err(|err| {
        let _ = note_error(
            &machine,
            run_id(selection).ok().as_deref(),
            &err.to_string(),
        );
    })?;
    let winget = program_files().ok().and_then(|pf| winget_path(&pf));
    let catalog = Catalog::embedded();
    let env = detect_env(&catalog);
    let sid = user_sid()?;
    let cfg = Config {
        machine: &machine,
        user_root: &user_root,
        selection,
        catalog: &catalog,
        env: &env,
        boot: &boot,
        poll: Duration::from_millis(500),
        idle: Duration::from_secs(2 * 60 * 60),
        resume,
        sid: &sid,
    };
    let runner = ProcessRunner {
        tail: TAIL,
        dir: Some(PathBuf::from(root.as_str()).join("System32")),
        env: Some(clean),
        kill_on_close: false,
    };
    let run = run_id(selection).ok();
    let note = |text: &str| {
        let _ = note_error(&machine, run.as_deref(), text);
    };
    let mut tasks = runner.clone();
    if resume && let Err(err) = remove_task(&mut tasks, &root, &machine, true) {
        note(&err);
    }
    let mut exec = System::new(
        catalog.clone(),
        winget,
        root.clone(),
        runner,
        machine.clone(),
    );
    exec.install = match install_target(held) {
        Ok(install) => Some(install),
        Err(err) => {
            note(&format!("No se sabe dónde instalar WinOSRust: {err}"));
            None
        }
    };
    exec.settings = Some(Box::new(WinSettings));
    exec.dirs = machine_dirs();
    let report = worker::run_then(&cfg, &mut exec, &mut |report| {
        let Some(run) = &run else {
            return;
        };
        let target = match report.filter(|r| r.worker_reboot) {
            None => None,
            Some(_) => resume_target(selection).unwrap_or_else(|err| {
                note(&err);
                None
            }),
        };
        if let Err(err) = after_run(&mut tasks, &root, &machine, run, target.as_ref()) {
            note(&err);
        }
    });
    if let Err(err) = empty_dir(&machine.join(TEMP)) {
        let _ = note_error(
            &machine,
            run_id(selection).ok().as_deref(),
            &format!("No se pudo vaciar la carpeta temporal: {err}"),
        );
    }
    report
}

fn machine_dirs() -> Option<Dirs> {
    (|| {
        Ok::<_, io::Error>(Dirs {
            apps: program_files()?.join("WinOSRust").join("apps"),
            programs: known_folder(&FOLDERID_CommonPrograms)?,
            startup: known_folder(&FOLDERID_CommonStartup)?,
            fonts: known_folder(&FOLDERID_Fonts)?,
        })
    })()
    .ok()
}

fn undo() -> Result<bool, WorkerError> {
    let machine = machine_dir()?;
    let root = system_root()?;
    let sid = user_sid()?;
    let task_root = root.clone();
    let mut undoer = Undoer {
        runner: plain_runner(&root, &machine)?,
        settings: WinSettings,
        winget: program_files().ok().and_then(|pf| winget_path(&pf)),
        root,
        machine: machine.clone(),
        work: machine.join(UNDO_WORK),
        pass: Process::Worker,
        user: None,
        dirs: machine_dirs(),
        launcher: Some(Catalog::embedded().winrust.launcher.sha256.clone()),
    };
    let user_root = local_app_data()?.join("WinOSRust");
    let mut drop_task = || {
        let removed = plain_runner(&task_root, &machine)
            .map_err(|err| err.to_string())
            .and_then(|mut runner| remove_task(&mut runner, &task_root, &machine, true));
        if let Err(err) = removed {
            let _ = note_error(&machine, None, &err);
        }
    };
    let results = undo_machine_with(
        &machine,
        &user_root,
        &mut undoer,
        Some(&sid),
        &mut drop_task,
    )?;
    for failed in results.iter().filter(|r| !r.ok) {
        let _ = note_error(
            &machine,
            None,
            &format!("{}: {}", failed.entry.entry.step(), failed.tail.join(" ")),
        );
    }
    Ok(results.iter().all(|r| r.ok))
}

pub fn worker_main(task: WorkerTask) -> ExitCode {
    let held = crate::holds_exe(&task)
        .then(|| std::env::current_exe().and_then(|exe| hold(&exe)))
        .and_then(Result::ok);
    match task {
        WorkerTask::Undo => match undo() {
            Ok(true) => ExitCode::SUCCESS,
            Ok(false) => ExitCode::from(UNDO_PARTIAL),
            Err(err) => {
                if let Ok(machine) = machine_dir() {
                    let _ = note_error(&machine, None, &err.to_string());
                }
                eprintln!("{err}");
                ExitCode::FAILURE
            }
        },
        WorkerTask::UninstallSelf => {
            let result = machine_dir()
                .map_err(|err| err.to_string())
                .and_then(|machine| {
                    uninstall(&machine).inspect_err(|err| {
                        let _ = note_error(&machine, None, err);
                    })
                });
            match result {
                Ok(Removed::Now) => ExitCode::SUCCESS,
                Ok(Removed::AtReboot) => ExitCode::from(REMOVED_LATER),
                Err(err) => {
                    eprintln!("{err}");
                    ExitCode::FAILURE
                }
            }
        }
        WorkerTask::Apply(selection) => applied(apply(&selection, held.is_some(), false)),
        WorkerTask::Resume(selection) => applied(apply(&selection, held.is_some(), true)),
    }
}

fn applied(result: Result<worker::Report, WorkerError>) -> ExitCode {
    match result {
        Ok(report) => ExitCode::from(report.exit.code()),
        Err(err) => {
            eprintln!("{err}");
            ExitCode::FAILURE
        }
    }
}
