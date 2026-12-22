#![allow(non_snake_case)]

mod mapping;
mod service;

use std::ffi::c_void;
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicPtr, AtomicUsize, Ordering};
use windows::Win32::{
    Foundation::*,
    System::{Com::*, LibraryLoader::GetModuleFileNameW, Registry::*},
    UI::TextServices::*,
};
use windows::core::{
    BOOL, Error, GUID, HRESULT, IUnknown, Interface, PCWSTR, Ref, Result, implement, w,
};

const CLASS: GUID = GUID::from_u128(0x3ef98ef3_8d25_43e2_ba16_ed3e45e7b5ae);
#[cfg(target_pointer_width = "64")]
const PROFILE: GUID = GUID::from_u128(0xfc1088bf_6ba4_4066_983e_28a25ce8f40f);
#[cfg(target_pointer_width = "64")]
const JAPANESE: u16 = 0x0411;
const COM_KEY: PCWSTR = w!("Software\\Classes\\CLSID\\{3EF98EF3-8D25-43E2-BA16-ED3E45E7B5AE}");
const INPROC_KEY: PCWSTR =
    w!("Software\\Classes\\CLSID\\{3EF98EF3-8D25-43E2-BA16-ED3E45E7B5AE}\\InprocServer32");
const HISTORY: PCWSTR = w!("Software\\YY IME Rust\\ConversionHistory");
static MODULE: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());
static OBJECTS: AtomicUsize = AtomicUsize::new(0);

#[derive(Debug)]
struct Lifetime;
impl Lifetime {
    fn new() -> Self {
        OBJECTS.fetch_add(1, Ordering::Relaxed);
        Self
    }
}
impl Drop for Lifetime {
    fn drop(&mut self) {
        OBJECTS.fetch_sub(1, Ordering::Relaxed);
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

fn module_path() -> Result<Vec<u16>> {
    let mut path = vec![0; 32768];
    let count =
        unsafe { GetModuleFileNameW(Some(HMODULE(MODULE.load(Ordering::Relaxed))), &mut path) }
            as usize;
    if count == 0 || count >= path.len() {
        return Err(Error::from_hresult(E_FAIL));
    }
    path.truncate(count);
    Ok(path)
}

fn dictionary_path() -> Result<PathBuf> {
    let path = module_path()?;
    Ok(PathBuf::from(std::ffi::OsString::from_wide(&path)).with_file_name("dictionary.bin"))
}

fn guard<T>(f: impl FnOnce() -> Result<T>) -> Result<T> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f))
        .unwrap_or_else(|_| Err(Error::from_hresult(E_FAIL)))
}

#[implement(IClassFactory)]
struct Factory(Lifetime);

impl IClassFactory_Impl for Factory_Impl {
    fn CreateInstance(
        &self,
        outer: Ref<IUnknown>,
        iid: *const GUID,
        object: *mut *mut c_void,
    ) -> Result<()> {
        if iid.is_null() || object.is_null() {
            return Err(Error::from_hresult(E_POINTER));
        }
        unsafe {
            *object = std::ptr::null_mut();
        }
        if !outer.is_null() {
            return Err(Error::from_hresult(CLASS_E_NOAGGREGATION));
        }
        guard(|| {
            let service: ITfTextInputProcessorEx = service::Service::new().into();
            unsafe { service.query(iid, object).ok() }
        })
    }

    fn LockServer(&self, lock: BOOL) -> Result<()> {
        if lock.as_bool() {
            OBJECTS.fetch_add(1, Ordering::Relaxed);
        } else {
            let _ =
                OBJECTS.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_sub(1));
        }
        Ok(())
    }
}

#[unsafe(no_mangle)]
extern "system" fn DllMain(instance: HINSTANCE, reason: u32, _: *const c_void) -> BOOL {
    if reason == 1 {
        MODULE.store(instance.0, Ordering::Relaxed);
    }
    true.into()
}

#[unsafe(no_mangle)]
extern "system" fn DllGetClassObject(
    class: *const GUID,
    iid: *const GUID,
    object: *mut *mut c_void,
) -> HRESULT {
    guard(|| {
        if class.is_null() || iid.is_null() || object.is_null() {
            return Err(Error::from_hresult(E_POINTER));
        }
        unsafe {
            *object = std::ptr::null_mut();
        }
        if unsafe { *class } != CLASS {
            return Err(Error::from_hresult(CLASS_E_CLASSNOTAVAILABLE));
        }
        let factory: IClassFactory = Factory(Lifetime::new()).into();
        unsafe { factory.query(iid, object).ok() }
    })
    .into()
}

#[unsafe(no_mangle)]
extern "system" fn DllCanUnloadNow() -> HRESULT {
    if OBJECTS.load(Ordering::Relaxed) == 0 {
        S_OK
    } else {
        S_FALSE
    }
}

fn com_value(key: PCWSTR, name: PCWSTR, value: &[u16]) -> Result<()> {
    unsafe {
        RegSetKeyValueW(
            HKEY_LOCAL_MACHINE,
            key,
            name,
            REG_SZ.0,
            Some(value.as_ptr().cast()),
            (value.len() * 2) as u32,
        )
        .ok()
    }
}

#[cfg(target_pointer_width = "64")]
fn profile(install: bool) -> Result<()> {
    unsafe {
        let profiles: ITfInputProcessorProfiles =
            CoCreateInstance(&CLSID_TF_InputProcessorProfiles, None, CLSCTX_INPROC_SERVER)?;
        let categories: ITfCategoryMgr =
            CoCreateInstance(&CLSID_TF_CategoryMgr, None, CLSCTX_INPROC_SERVER)?;
        if install {
            profiles.Register(&CLASS)?;
            let title: Vec<u16> = "YY IME (Rust)".encode_utf16().collect();
            let added = profiles
                .AddLanguageProfile(&CLASS, JAPANESE, &PROFILE, &title, &[], 0)
                .and_then(|()| {
                    categories.RegisterCategory(&CLASS, &GUID_TFCAT_TIP_KEYBOARD, &CLASS)
                });
            if added.is_err() {
                let _ = profiles.Unregister(&CLASS);
            }
            added
        } else {
            let _ = categories.UnregisterCategory(&CLASS, &GUID_TFCAT_TIP_KEYBOARD, &CLASS);
            let _ = profiles.RemoveLanguageProfile(&CLASS, JAPANESE, &PROFILE);
            profiles.Unregister(&CLASS)
        }
    }
}

#[cfg(target_pointer_width = "32")]
fn profile(_: bool) -> Result<()> {
    Ok(())
}

fn with_com(action: impl FnOnce() -> Result<()>) -> Result<()> {
    let initialized = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    if initialized.is_err() && initialized != RPC_E_CHANGED_MODE {
        return initialized.ok();
    }
    struct Uninitialize(bool);
    impl Drop for Uninitialize {
        fn drop(&mut self) {
            if self.0 {
                unsafe { CoUninitialize() }
            }
        }
    }
    let _apartment = Uninitialize(initialized.is_ok());
    action()
}

#[unsafe(no_mangle)]
extern "system" fn DllRegisterServer() -> HRESULT {
    guard(|| {
        with_com(|| {
            let mut name = module_path()?;
            name.push(0);
            let result = com_value(INPROC_KEY, PCWSTR::null(), &name)
                .and_then(|()| com_value(INPROC_KEY, w!("ThreadingModel"), &wide("Apartment")))
                .and_then(|()| profile(true));
            if result.is_err() {
                let _ = unsafe { RegDeleteTreeW(HKEY_LOCAL_MACHINE, COM_KEY) };
            }
            result
        })
    })
    .into()
}

#[unsafe(no_mangle)]
extern "system" fn DllUnregisterServer() -> HRESULT {
    guard(|| {
        let _ = with_com(|| profile(false));
        let error = unsafe { RegDeleteTreeW(HKEY_LOCAL_MACHINE, COM_KEY) };
        if error == ERROR_FILE_NOT_FOUND {
            Ok(())
        } else {
            error.ok()
        }
    })
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn factory_returns_tsf_interfaces() {
        let mut ptr = std::ptr::null_mut();
        assert_eq!(
            DllGetClassObject(&CLASS, &IClassFactory::IID, &mut ptr),
            S_OK
        );
        let factory = unsafe { IClassFactory::from_raw(ptr) };
        let service: ITfTextInputProcessorEx = unsafe { factory.CreateInstance(None) }.unwrap();
        assert!(service.cast::<ITfKeyEventSink>().is_ok());
        assert!(service.cast::<ITfCompositionSink>().is_ok());
        assert!(service.cast::<ITfThreadMgrEventSink>().is_ok());
    }
}
