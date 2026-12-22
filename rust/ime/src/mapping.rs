use std::fs::{File, OpenOptions};
use std::io::{Error, ErrorKind, Result};
use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
use std::path::Path;
use windows::Win32::{
    Foundation::{CloseHandle, HANDLE},
    System::Memory::*,
};

const FILE_SHARE_READ: u32 = 1;

/// A file mapped with `PAGE_READONLY` only. General-purpose mapping crates also probe for
/// writable and executable access, which a DLL loaded into every application must not do.
pub struct Mapping {
    view: MEMORY_MAPPED_VIEW_ADDRESS,
    len: usize,
    // Denies writes and deletion while the view is live.
    _file: File,
}

// SAFETY: The view is immutable and stays valid until `Mapping` is dropped.
unsafe impl Send for Mapping {}
unsafe impl Sync for Mapping {}

impl Mapping {
    pub fn open(path: &Path) -> Result<Self> {
        let file = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .open(path)?;
        let len = usize::try_from(file.metadata()?.len())
            .ok()
            .filter(|len| isize::try_from(*len).is_ok())
            .ok_or_else(|| Error::from(ErrorKind::InvalidData))?;
        let view = unsafe {
            let handle = CreateFileMappingW(
                HANDLE(file.as_raw_handle()),
                None,
                PAGE_READONLY,
                0,
                0,
                None,
            )?;
            let view = MapViewOfFile(handle, FILE_MAP_READ, 0, 0, len);
            let error = Error::last_os_error();
            let _ = CloseHandle(handle);
            if view.Value.is_null() {
                return Err(error);
            }
            view
        };
        Ok(Self {
            view,
            len,
            _file: file,
        })
    }
}

impl AsRef<[u8]> for Mapping {
    fn as_ref(&self) -> &[u8] {
        // SAFETY: `view` covers `len` readable bytes and the file cannot be modified.
        unsafe { std::slice::from_raw_parts(self.view.Value.cast(), self.len) }
    }
}

impl Drop for Mapping {
    fn drop(&mut self) {
        let _ = unsafe { UnmapViewOfFile(self.view) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_a_file_read_only() {
        let path = std::env::temp_dir().join(format!("yy-ime-mapping-{}", std::process::id()));
        std::fs::write(&path, b"YYD1").unwrap();
        let mapping = Mapping::open(&path).unwrap();
        assert_eq!(mapping.as_ref(), b"YYD1");
        assert!(OpenOptions::new().write(true).open(&path).is_err());
        drop(mapping);
        std::fs::write(&path, b"").unwrap();
        assert!(Mapping::open(&path).is_err());
        std::fs::remove_file(path).unwrap();
    }
}
