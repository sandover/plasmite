//! Check that an NTFS path still names the file held by a writer.

use std::ffi::c_void;
use std::fs::File;
use std::os::windows::{ffi::OsStrExt, io::AsRawHandle};
use std::path::Path;
use std::sync::OnceLock;

use windows_sys::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_GENERIC_READ, FILE_ID_INFO, FileIdInfo,
    GetFileInformationByHandleEx,
};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};

use super::{Error, ntfs_file_identity, require_windows_path};

pub(super) struct FilePath {
    identity: Option<(u32, u32, u32)>,
    by_name: Option<ByName>,
}

impl FilePath {
    pub(super) fn new(file: &File, path: &Path) -> Self {
        let identity = ntfs_file_identity(file);
        Self {
            identity,
            by_name: identity.and_then(|(_, hi, lo)| ByName::new(file, path, hi, lo)),
        }
    }

    pub(super) fn check(&self, file: &File, path: &Path) -> Result<(), Error> {
        if self.by_name.as_ref().is_some_and(ByName::matches) {
            return Ok(());
        }
        require_windows_path(file, path, self.identity)
    }
}

type Lookup = unsafe extern "system" fn(*const u16, i32, *mut c_void, u32) -> i32;

// FILE_INFO_BY_NAME_CLASS values and structure layouts from the Windows SDK.
const FILE_STAT_BY_NAME: i32 = 0;
const FILE_STAT_BASIC_BY_NAME: i32 = 3;

#[derive(Default)]
#[repr(C)]
struct FileStat {
    index: u64,
    times_and_lengths: [i64; 6],
    attributes: u32,
    reparse_tag: u32,
    links: u32,
    effective_access: u32,
}

#[derive(Default)]
#[repr(C)]
struct BasicFileStat {
    index: u64,
    times_and_lengths: [i64; 6],
    attributes: u32,
    reparse_tag: u32,
    links: u32,
    device_type: u32,
    device_characteristics: u32,
    reserved: u32,
    volume: u64,
    file_id: [u8; 16],
}

struct ByName {
    lookup: Lookup,
    path: Vec<u16>,
    index: u64,
    volume: u64,
    file_id: [u8; 16],
}

impl ByName {
    fn new(file: &File, path: &Path, hi: u32, lo: u32) -> Option<Self> {
        // Resolve this at runtime so older Windows versions can load Plasmite.
        static LOOKUP: OnceLock<Option<Lookup>> = OnceLock::new();
        let lookup = (*LOOKUP.get_or_init(|| {
            let kernel: Vec<_> = "kernel32.dll\0".encode_utf16().collect();
            // SAFETY: The names are terminated and the resolved function has the SDK signature.
            unsafe {
                let module = GetModuleHandleW(kernel.as_ptr());
                if module.is_null() {
                    return None;
                }
                let address = GetProcAddress(module, c"GetFileInformationByName".as_ptr().cast())?;
                Some(std::mem::transmute::<
                    unsafe extern "system" fn() -> isize,
                    Lookup,
                >(address))
            }
        }))?;
        let mut info = FILE_ID_INFO::default();
        // SAFETY: The open handle is valid and `info` matches FileIdInfo.
        if unsafe {
            GetFileInformationByHandleEx(
                file.as_raw_handle(),
                FileIdInfo,
                (&mut info as *mut FILE_ID_INFO).cast(),
                size_of::<FILE_ID_INFO>() as u32,
            )
        } == 0
        {
            return None;
        }
        let by_name = Self {
            lookup,
            path: path
                .as_os_str()
                .encode_wide()
                .chain(std::iter::once(0))
                .collect(),
            index: (u64::from(hi) << 32) | u64::from(lo),
            volume: info.VolumeSerialNumber,
            file_id: info.FileId.Identifier,
        };
        // A Windows version can export the function before supporting both queries.
        by_name.matches().then_some(by_name)
    }

    fn matches(&self) -> bool {
        let mut basic = BasicFileStat::default();
        // SAFETY: The path is terminated and the output matches the requested class.
        if unsafe {
            (self.lookup)(
                self.path.as_ptr(),
                FILE_STAT_BASIC_BY_NAME,
                (&mut basic as *mut BasicFileStat).cast(),
                size_of::<BasicFileStat>() as u32,
            )
        } == 0
            || basic.index != self.index
            || basic.volume != self.volume
            || basic.file_id != self.file_id
            || basic.attributes & FILE_ATTRIBUTE_REPARSE_POINT != 0
        {
            return false;
        }
        // The `File::open` fallback asks for read access. Check it here too.
        let mut access = FileStat::default();
        // SAFETY: The path is terminated and the output matches the requested class.
        let checked = unsafe {
            (self.lookup)(
                self.path.as_ptr(),
                FILE_STAT_BY_NAME,
                (&mut access as *mut FileStat).cast(),
                size_of::<FileStat>() as u32,
            ) != 0
        };
        checked
            && access.index == self.index
            && access.effective_access & FILE_GENERIC_READ == FILE_GENERIC_READ
            && access.attributes & FILE_ATTRIBUTE_REPARSE_POINT == 0
    }
}
