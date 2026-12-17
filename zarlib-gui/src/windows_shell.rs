use std::ffi::{OsString, c_void};
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{
    CLASS_E_NOAGGREGATION, E_FAIL, E_INVALIDARG, E_POINTER, E_UNEXPECTED, POINTL,
};
use windows::Win32::System::Com::{
    CLSCTX_LOCAL_SERVER, COINIT_APARTMENTTHREADED, CoInitializeEx, CoRegisterClassObject,
    CoRevokeClassObject, CoTaskMemFree, CoUninitialize, IClassFactory, IClassFactory_Impl,
    IDataObject, REGCLS_MULTIPLEUSE,
};
use windows::Win32::System::Ole::{DROPEFFECT, DROPEFFECT_COPY, IDropTarget, IDropTarget_Impl};
use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
use windows::Win32::UI::Shell::{
    IShellItemArray, SHCreateShellItemArrayFromDataObject, SIGDN_FILESYSPATH,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetMessageW, KillTimer, MB_ICONERROR, MB_OK, MSG, MessageBoxW, SetTimer,
    TranslateMessage, WM_TIMER,
};
use windows::core::{self as windows_core, GUID, IUnknown, Interface, PCWSTR, Ref, implement, w};

const CREATE_VERB_CLSID: GUID = GUID::from_u128(0xb3c0ce8e_5f37_43c2_a0b8_3cc65cd40939);
const IDLE_TIMEOUT: Duration = Duration::from_secs(30);

struct ServerState {
    objects: AtomicUsize,
    locks: AtomicUsize,
    last_activity: Mutex<Instant>,
}

impl ServerState {
    fn touch(&self) {
        let mut last_activity = self
            .last_activity
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        *last_activity = Instant::now();
    }

    fn release(&self) {
        self.objects.fetch_sub(1, Ordering::SeqCst);
        self.touch();
    }

    fn is_idle_for(&self, idle_for: Duration) -> bool {
        self.objects.load(Ordering::SeqCst) == 0
            && self.locks.load(Ordering::SeqCst) == 0
            && self
                .last_activity
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .elapsed()
                >= idle_for
    }
}

#[implement(IClassFactory)]
struct CreateFactory {
    state: Arc<ServerState>,
}

impl IClassFactory_Impl for CreateFactory_Impl {
    fn CreateInstance(
        &self,
        outer: Ref<IUnknown>,
        iid: *const GUID,
        result: *mut *mut c_void,
    ) -> windows_core::Result<()> {
        if result.is_null() || iid.is_null() {
            return Err(E_POINTER.into());
        }
        unsafe { *result = std::ptr::null_mut() };
        if !outer.is_null() {
            return Err(CLASS_E_NOAGGREGATION.into());
        }
        self.state.touch();
        self.state.objects.fetch_add(1, Ordering::SeqCst);
        let target: IDropTarget = CreateTarget {
            state: self.state.clone(),
        }
        .into();
        unsafe { target.query(iid, result).ok() }
    }

    fn LockServer(&self, lock: windows_core::BOOL) -> windows_core::Result<()> {
        if lock.as_bool() {
            self.state.locks.fetch_add(1, Ordering::SeqCst);
        } else {
            let decremented =
                self.state
                    .locks
                    .try_update(Ordering::SeqCst, Ordering::SeqCst, |current| {
                        current.checked_sub(1)
                    });
            if decremented.is_err() {
                return Err(E_UNEXPECTED.into());
            }
        }
        self.state.touch();
        Ok(())
    }
}

#[implement(IDropTarget)]
struct CreateTarget {
    state: Arc<ServerState>,
}

impl Drop for CreateTarget {
    fn drop(&mut self) {
        self.state.release();
    }
}

impl IDropTarget_Impl for CreateTarget_Impl {
    fn DragEnter(
        &self,
        _data: Ref<IDataObject>,
        _keys: MODIFIERKEYS_FLAGS,
        _point: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> windows_core::Result<()> {
        self.DragOver(_keys, _point, effect)
    }

    fn DragOver(
        &self,
        _keys: MODIFIERKEYS_FLAGS,
        _point: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> windows_core::Result<()> {
        if effect.is_null() {
            return Err(E_POINTER.into());
        }
        self.state.touch();
        unsafe { *effect = DROPEFFECT_COPY };
        Ok(())
    }

    fn DragLeave(&self) -> windows_core::Result<()> {
        self.state.touch();
        Ok(())
    }

    fn Drop(
        &self,
        data: Ref<IDataObject>,
        _keys: MODIFIERKEYS_FLAGS,
        _point: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> windows_core::Result<()> {
        if effect.is_null() {
            return Err(E_POINTER.into());
        }
        unsafe { *effect = DROPEFFECT(0) };
        self.state.touch();
        let result = create_from_selection(data);
        match result {
            Ok(()) => {
                unsafe { *effect = DROPEFFECT_COPY };
                Ok(())
            }
            Err(error) => {
                show_error(&format!("Could not open the selected items: {error}"));
                Err(error)
            }
        }
    }
}

fn create_from_selection(data: Ref<IDataObject>) -> windows_core::Result<()> {
    let paths = selection_paths(data)?;
    let executable = std::env::current_exe()
        .map_err(|error| windows_core::Error::new(E_FAIL, error.to_string()))?;
    create_command(executable, &paths)
        .spawn()
        .map_err(|error| windows_core::Error::new(E_FAIL, error.to_string()))?;
    Ok(())
}

fn selection_paths(data: Ref<IDataObject>) -> windows_core::Result<Vec<PathBuf>> {
    let items: IShellItemArray = unsafe { SHCreateShellItemArrayFromDataObject(data.ok()?)? };
    paths_from_items(&items)
}

fn paths_from_items(items: &IShellItemArray) -> windows_core::Result<Vec<PathBuf>> {
    let count = unsafe { items.GetCount()? };
    if count == 0 {
        return Err(windows_core::Error::new(
            E_INVALIDARG,
            "The selection is empty.",
        ));
    }
    let mut paths = Vec::with_capacity(count as usize);
    for index in 0..count {
        let item = unsafe { items.GetItemAt(index)? };
        let name = unsafe { item.GetDisplayName(SIGDN_FILESYSPATH)? };
        let path = PathBuf::from(OsString::from_wide(unsafe { name.as_wide() }));
        unsafe { CoTaskMemFree(Some(name.0.cast())) };
        paths.push(path);
    }
    Ok(paths)
}

fn create_command(executable: PathBuf, paths: &[PathBuf]) -> std::process::Command {
    let mut command = std::process::Command::new(executable);
    command.args(["--context", "create", "--"]).args(paths);
    command
}

pub fn show_error(message: &str) {
    let message: Vec<u16> = message.encode_utf16().chain(Some(0)).collect();
    unsafe {
        MessageBoxW(
            None,
            PCWSTR(message.as_ptr()),
            w!("ZAR Archive Manager"),
            MB_OK | MB_ICONERROR,
        );
    }
}

pub fn run() -> windows_core::Result<()> {
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()? };
    let result = run_initialized();
    unsafe { CoUninitialize() };
    result
}

fn run_initialized() -> windows_core::Result<()> {
    let state = Arc::new(ServerState {
        objects: AtomicUsize::new(0),
        locks: AtomicUsize::new(0),
        last_activity: Mutex::new(Instant::now()),
    });
    let factory: IClassFactory = CreateFactory {
        state: state.clone(),
    }
    .into();
    let registration = unsafe {
        CoRegisterClassObject(
            &CREATE_VERB_CLSID,
            &factory,
            CLSCTX_LOCAL_SERVER,
            REGCLS_MULTIPLEUSE,
        )?
    };
    let timer = unsafe { SetTimer(None, 0, 1000, None) };
    let result = if timer == 0 {
        Err(windows_core::Error::from_thread())
    } else {
        let mut message = MSG::default();
        loop {
            let status = unsafe { GetMessageW(&mut message, None, 0, 0) }.0;
            if status == -1 {
                break Err(windows_core::Error::from_thread());
            }
            if status == 0 {
                break Ok(());
            }
            if message.message == WM_TIMER
                && message.wParam.0 == timer
                && state.is_idle_for(IDLE_TIMEOUT)
            {
                break Ok(());
            }
            unsafe {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
    };
    let timer_result = if timer != 0 {
        unsafe { KillTimer(None, timer) }
    } else {
        Ok(())
    };
    let revoke_result = unsafe { CoRevokeClassObject(registration) };
    result.and(timer_result).and(revoke_result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::System::Com::IBindCtx;
    use windows::Win32::UI::Shell::{
        ILFindLastID, SHCreateDataObject, SHCreateShellItemArrayFromIDLists, SHParseDisplayName,
    };

    fn item_id(path: &std::path::Path) -> *mut windows::Win32::UI::Shell::Common::ITEMIDLIST {
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        let mut id = std::ptr::null_mut();
        unsafe {
            SHParseDisplayName(PCWSTR(wide.as_ptr()), None::<&IBindCtx>, &mut id, 0, None)
                .expect("parse selected path");
        }
        id
    }

    fn sample_selection(directory: &std::path::Path) -> (IShellItemArray, Vec<PathBuf>) {
        let expected = vec![
            directory.join("first file.txt"),
            directory.join("Grüße.txt"),
            directory.join("a folder"),
        ];
        std::fs::write(&expected[0], b"a").unwrap();
        std::fs::write(&expected[1], b"b").unwrap();
        std::fs::create_dir(&expected[2]).unwrap();
        let ids: Vec<_> = expected.iter().map(|path| item_id(path)).collect();
        let id_refs: Vec<_> = ids.iter().map(|id| *id as *const _).collect();
        let array = unsafe { SHCreateShellItemArrayFromIDLists(&id_refs) }
            .expect("create shell item array");
        for id in ids {
            unsafe { CoTaskMemFree(Some(id.cast())) };
        }
        (array, expected)
    }

    #[test]
    fn shell_selection_preserves_all_files_and_folders() -> windows_core::Result<()> {
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()? };
        let directory = tempfile::tempdir().unwrap();
        let (array, expected) = sample_selection(directory.path());
        let paths = paths_from_items(&array)?;
        assert_eq!(paths, expected);

        let command = create_command(PathBuf::from("zarg.exe"), &paths);
        let args: Vec<_> = command.get_args().collect();
        assert_eq!(&args[..3], ["--context", "create", "--"]);
        assert_eq!(
            &args[3..],
            expected
                .iter()
                .map(|path| path.as_os_str())
                .collect::<Vec<_>>()
        );
        drop(array);
        unsafe { CoUninitialize() };
        Ok(())
    }

    #[test]
    fn drop_target_reports_copy_effect_and_rejects_null_outputs() -> windows_core::Result<()> {
        let state = Arc::new(ServerState {
            objects: AtomicUsize::new(0),
            locks: AtomicUsize::new(0),
            last_activity: Mutex::new(Instant::now()),
        });
        let factory: IClassFactory = CreateFactory {
            state: state.clone(),
        }
        .into();
        let target: IDropTarget = unsafe { factory.CreateInstance(None::<&IUnknown>)? };
        let point = POINTL::default();
        let mut effect = DROPEFFECT(0);

        unsafe {
            target.DragEnter(
                None::<&IDataObject>,
                MODIFIERKEYS_FLAGS(0),
                point,
                &mut effect,
            )?;
            assert_eq!(effect, DROPEFFECT_COPY);
            target.DragLeave()?;
            assert!(
                target
                    .DragOver(MODIFIERKEYS_FLAGS(0), point, std::ptr::null_mut())
                    .is_err()
            );
            assert!(
                target
                    .Drop(
                        None::<&IDataObject>,
                        MODIFIERKEYS_FLAGS(0),
                        point,
                        std::ptr::null_mut(),
                    )
                    .is_err()
            );
        }

        let inner: IUnknown = target.cast()?;
        assert!(unsafe {
            factory
                .CreateInstance::<_, IDropTarget>(Some(&inner))
                .is_err()
        });
        assert_eq!(state.objects.load(Ordering::SeqCst), 1);
        drop(inner);
        drop(target);
        assert_eq!(state.objects.load(Ordering::SeqCst), 0);
        Ok(())
    }

    #[test]
    fn selection_data_object_is_converted() -> windows_core::Result<()> {
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()? };
        let directory = tempfile::tempdir().unwrap();
        let (array, expected) = sample_selection(directory.path());
        let parent = item_id(directory.path());
        let ids: Vec<_> = expected.iter().map(|path| item_id(path)).collect();
        let children: Vec<_> = ids
            .iter()
            .map(|id| unsafe { ILFindLastID(*id) as *const _ })
            .collect();
        let data: IDataObject =
            unsafe { SHCreateDataObject(Some(parent), Some(&children), None::<&IDataObject>)? };
        for id in ids {
            unsafe { CoTaskMemFree(Some(id.cast())) };
        }
        unsafe { CoTaskMemFree(Some(parent.cast())) };
        assert_eq!(selection_paths(Ref::<IDataObject>::from(&data))?, expected);
        drop(data);
        drop(array);
        unsafe { CoUninitialize() };
        Ok(())
    }

    #[test]
    fn null_shell_selection_is_rejected() {
        assert!(selection_paths(Ref::<IDataObject>::default()).is_err());
    }

    #[test]
    fn class_factory_tracks_active_drop_targets() -> windows_core::Result<()> {
        let state = Arc::new(ServerState {
            objects: AtomicUsize::new(0),
            locks: AtomicUsize::new(0),
            last_activity: Mutex::new(Instant::now()),
        });
        let factory: IClassFactory = CreateFactory {
            state: state.clone(),
        }
        .into();
        let target: IDropTarget = unsafe { factory.CreateInstance(None::<&IUnknown>)? };
        assert_eq!(state.objects.load(Ordering::SeqCst), 1);
        drop(target);
        assert_eq!(state.objects.load(Ordering::SeqCst), 0);
        unsafe { factory.LockServer(true)? };
        assert_eq!(state.locks.load(Ordering::SeqCst), 1);
        unsafe { factory.LockServer(false)? };
        assert_eq!(state.locks.load(Ordering::SeqCst), 0);
        assert!(unsafe { factory.LockServer(false) }.is_err());
        Ok(())
    }
}
