use crate::scan::Tree;
use std::{
    os::windows::ffi::OsStrExt,
    path::{Component, Path, PathBuf, Prefix},
};
use windows::{
    Win32::{
        Foundation::HWND,
        System::Com::{
            CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
        },
        UI::Shell::{
            FOF_ALLOWUNDO, FOF_WANTNUKEWARNING, FOFX_RECYCLEONDELETE, FileOperation,
            IFileOperation, IShellItem, SHCreateItemFromParsingName,
        },
    },
    core::{PCWSTR, Result as ComResult},
};
use windows_sys::Win32::{
    Storage::FileSystem::*,
    System::WindowsProgramming::{DRIVE_FIXED, DRIVE_REMOVABLE},
};

pub struct Volume {
    pub path: PathBuf,
    pub total: u64,
    pub free: u64,
    pub fixed: bool,
}
fn root(letter: u8) -> [u16; 4] {
    [letter as u16, 58, 92, 0]
}
pub fn fixed(path: &Path) -> bool {
    if let Some(Component::Prefix(prefix)) = path.components().next()
        && let Prefix::Disk(letter) = prefix.kind()
    {
        return unsafe { GetDriveTypeW(root(letter).as_ptr()) == DRIVE_FIXED };
    }
    false
}
pub fn volumes() -> Vec<Volume> {
    let mask = unsafe { GetLogicalDrives() };
    (b'A'..=b'Z')
        .filter(|&letter| mask & (1 << (letter - b'A')) != 0)
        .filter_map(|letter| unsafe {
            let path = root(letter);
            let kind = GetDriveTypeW(path.as_ptr());
            if !matches!(kind, DRIVE_FIXED | DRIVE_REMOVABLE) {
                return None;
            }
            let mut total = 0;
            let mut free = 0;
            if GetDiskFreeSpaceExW(path.as_ptr(), std::ptr::null_mut(), &mut total, &mut free) == 0
                || total == 0
            {
                return None;
            }
            Some(Volume {
                path: format!("{}:\\", letter as char).into(),
                total,
                free,
                fixed: kind == DRIVE_FIXED,
            })
        })
        .collect()
}

fn operation(owner: isize, paths: &[PathBuf]) -> ComResult<bool> {
    unsafe {
        let op: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
        op.SetOwnerWindow(HWND(owner as _))?;
        op.SetOperationFlags(FOFX_RECYCLEONDELETE | FOF_ALLOWUNDO | FOF_WANTNUKEWARNING)?;
        for path in paths {
            let wide: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
            let item: IShellItem = SHCreateItemFromParsingName(PCWSTR(wide.as_ptr()), None)?;
            op.DeleteItem(&item, None)?;
        }
        op.PerformOperations()?;
        Ok(!op.GetAnyOperationsAborted()?.as_bool())
    }
}

pub fn recycle(owner: isize, tree: &Tree, ids: &[u32]) -> Result<String, String> {
    if ids.is_empty() || !fixed(&tree.root) {
        return Err("Recycle is available on local fixed drives only.".into());
    }
    let paths: Vec<_> = ids
        .iter()
        .map(|&id| tree.verify(id))
        .collect::<std::io::Result<_>>()
        .map_err(|e| e.to_string())?;
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED)
            .ok()
            .map_err(|e| e.to_string())?;
    }
    let result = operation(owner, &paths);
    unsafe {
        CoUninitialize();
    }
    match result {
        Ok(true) if paths.iter().all(|p| matches!(p.try_exists(), Ok(false))) => {
            Ok(format!("Sent {} files to the Recycle Bin.", ids.len()))
        }
        Ok(_) => {
            Err("Windows cancelled or did not move every file. Check the refreshed results.".into())
        }
        Err(e) => Err(format!("Recycle request: {e}")),
    }
}
