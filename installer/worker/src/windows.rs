use std::ffi::{OsStr, OsString, c_void};
use std::fs;
use std::io;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::ptr::{null, null_mut};
use std::time::Duration;

use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_CANCELLED, ERROR_INSUFFICIENT_BUFFER, ERROR_SUCCESS, GetLastError, HANDLE,
    LocalFree, WAIT_TIMEOUT,
};
use windows_sys::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, GetNamedSecurityInfoW, SDDL_REVISION_1,
    SE_FILE_OBJECT,
};
use windows_sys::Win32::Security::{
    IsWellKnownSid, OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID, SECURITY_ATTRIBUTES,
    WinBuiltinAdministratorsSid, WinLocalSystemSid,
};
use windows_sys::Win32::Storage::FileSystem::{CreateDirectoryW, FILE_ATTRIBUTE_REPARSE_POINT};
use windows_sys::Win32::Storage::Packaging::Appx::{
    FindPackagesByPackageFamily, GetPackagePathByFullName, PACKAGE_FILTER_HEAD,
};
use windows_sys::Win32::System::Com::CoTaskMemFree;
use windows_sys::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RegGetValueW};
use windows_sys::Win32::System::SystemInformation::{GetSystemWindowsDirectoryW, GetTickCount64};
use windows_sys::Win32::System::Threading::{GetExitCodeProcess, INFINITE, WaitForSingleObject};
use windows_sys::Win32::UI::Shell::{
    FOLDERID_LocalAppData, FOLDERID_ProgramData, FOLDERID_ProgramFiles, KF_FLAG_DEFAULT,
    SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW,
    SHGetKnownFolderPath, ShellExecuteExW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::SW_HIDE;
use windows_sys::core::{GUID, PWSTR};

use winosrust_core::args::{SystemRoot, WinPath, icacls};
use winosrust_core::catalog::Catalog;
use winosrust_core::cli::WorkerTask;
use winosrust_core::rules::Env;

use crate::files::now;
use crate::process::{ProcessRunner, Runner};
use crate::system::{FAMILY, System, TAIL, newest_package, winget_in};
use crate::worker::{self, Config};

const MACHINE_SDDL: &str = "O:BAG:BAD:P(A;OICI;FA;;;BA)(A;OICI;FA;;;SY)(A;OICI;0x1200a9;;;BU)";
const BOOT_KEY: &str =
    r"SYSTEM\CurrentControlSet\Control\Session Manager\Memory Management\PrefetchParameters";

fn wide(s: impl AsRef<OsStr>) -> Vec<u16> {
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

fn known_folder(id: &GUID) -> io::Result<PathBuf> {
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

pub fn system_root() -> io::Result<SystemRoot> {
    let mut buf = [0u16; 512];
    let n = unsafe { GetSystemWindowsDirectoryW(buf.as_mut_ptr(), buf.len() as u32) } as usize;
    if n == 0 || n >= buf.len() {
        return Err(io::Error::last_os_error());
    }
    SystemRoot::new(&String::from_utf16_lossy(&buf[..n])).map_err(io::Error::other)
}

pub fn boot_id() -> String {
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
        format!("boot-{value}")
    } else {
        let up = unsafe { GetTickCount64() } / 1000;
        format!("up-{}", now().saturating_sub(up) / 600)
    }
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
    let family = wide(FAMILY);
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
        return None;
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
        return None;
    }
    let full: Vec<String> = names
        .iter()
        .take(count as usize)
        .map(|p| unsafe { from_wide_ptr(*p) })
        .collect();
    let dir = package_path(newest_package(&full)?)?;
    winget_in(&dir, program_files.to_str()?)
}

fn owned_by_admins(dir: &Path) -> bool {
    let path = wide(dir);
    let mut owner: PSID = null_mut();
    let mut sd: PSECURITY_DESCRIPTOR = null_mut();
    let rc = unsafe {
        GetNamedSecurityInfoW(
            path.as_ptr(),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION,
            &mut owner,
            null_mut(),
            null_mut(),
            null_mut(),
            &mut sd,
        )
    };
    let ok = rc == ERROR_SUCCESS
        && !owner.is_null()
        && unsafe {
            IsWellKnownSid(owner, WinBuiltinAdministratorsSid) != 0
                || IsWellKnownSid(owner, WinLocalSystemSid) != 0
        };
    if !sd.is_null() {
        unsafe { LocalFree(sd) };
    }
    ok
}

fn create_secured(dir: &Path) -> io::Result<()> {
    let sddl = wide(MACHINE_SDDL);
    let mut sd: PSECURITY_DESCRIPTOR = null_mut();
    let converted = unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            SDDL_REVISION_1,
            &mut sd,
            null_mut(),
        )
    };
    if converted == 0 {
        return Err(io::Error::last_os_error());
    }
    let attrs = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: sd,
        bInheritHandle: 0,
    };
    let path = wide(dir);
    let created = unsafe { CreateDirectoryW(path.as_ptr(), &attrs) };
    let err = io::Error::last_os_error();
    unsafe { LocalFree(sd) };
    if created == 0 { Err(err) } else { Ok(()) }
}

pub fn secure_machine_dir(root: &SystemRoot, dir: &Path) -> io::Result<()> {
    if let Ok(meta) = fs::symlink_metadata(dir) {
        let reparse = meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0;
        if reparse || !meta.is_dir() || !owned_by_admins(dir) {
            let mut aside = dir.as_os_str().to_owned();
            aside.push(format!(".old-{}", now()));
            fs::rename(dir, aside)?;
        }
    }
    if !dir.exists() {
        if let Some(parent) = dir.parent() {
            fs::create_dir_all(parent)?;
        }
        return create_secured(dir);
    }
    let text = dir
        .to_str()
        .ok_or_else(|| io::Error::other("the ProgramData path is not valid UTF-16"))?;
    let path = WinPath::new(text).map_err(io::Error::other)?;
    let mut runner = ProcessRunner { tail: TAIL };
    for cmd in icacls(root, &path) {
        let result = runner.run(&cmd, Duration::from_secs(60))?;
        if result.code != Some(0) {
            return Err(io::Error::other(format!(
                "icacls: {}",
                result.tail.join(" | ")
            )));
        }
    }
    Ok(())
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
    let exe = std::env::current_exe().map_err(LaunchError::Failed)?;
    let verb = wide("runas");
    let file = wide(&exe);
    let params = wide(format!("--worker \"{}\"", selection.as_str()));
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

fn apply(selection: &Path) -> Result<worker::Report, crate::WorkerError> {
    let machine = program_data()?.join("WinOSRust");
    let root = system_root()?;
    secure_machine_dir(&root, &machine)?;
    let winget = program_files().ok().and_then(|pf| winget_path(&pf));
    let boot = boot_id();
    let catalog = Catalog::embedded();
    let env = Env::default();
    let cfg = Config {
        machine: &machine,
        selection,
        catalog: &catalog,
        env: &env,
        boot: &boot,
        poll: Duration::from_millis(500),
        idle: Duration::from_secs(2 * 60 * 60),
    };
    let mut exec = System::new(catalog.clone(), winget, root, ProcessRunner { tail: TAIL });
    worker::run(&cfg, &mut exec)
}

pub fn worker_main(task: WorkerTask) -> ExitCode {
    match task {
        WorkerTask::Undo => ExitCode::from(5),
        WorkerTask::Apply(selection) => match apply(&selection) {
            Ok(report) => ExitCode::from(report.exit.code()),
            Err(err) => {
                eprintln!("{err}");
                ExitCode::FAILURE
            }
        },
    }
}
