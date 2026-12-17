#[cfg(not(target_os = "wasi"))]
use std::io;

pub(super) fn worker_priority() -> Option<u32> {
    resolve_priority(super::common::worker_overrides().cpu_priority, || {
        std::env::var("ZARLIB_CPU_PRIORITY")
    })
}

fn resolve_priority(
    override_priority: Option<u32>,
    environment: impl FnOnce() -> Result<String, std::env::VarError>,
) -> Option<u32> {
    if let Some(value) = override_priority {
        return supported_priority(value);
    }
    let value = match environment() {
        Ok(value) => value,
        Err(std::env::VarError::NotPresent) => return None,
        Err(error) => {
            eprintln!("warning: invalid ZARLIB_CPU_PRIORITY: {error}");
            return None;
        }
    };
    match value.parse::<u32>() {
        Ok(value) => supported_priority(value),
        Err(_) => {
            eprintln!(
                "warning: invalid ZARLIB_CPU_PRIORITY {value:?}; expected a nonnegative integer"
            );
            None
        }
    }
}

fn supported_priority(value: u32) -> Option<u32> {
    supported_priority_for_platform(
        value,
        cfg!(any(target_os = "linux", target_os = "macos", windows)),
    )
}

fn supported_priority_for_platform(value: u32, supported: bool) -> Option<u32> {
    if value == 0 {
        None
    } else if supported {
        Some(value)
    } else {
        eprintln!("warning: ZARLIB_CPU_PRIORITY is not supported on this platform");
        None
    }
}

#[cfg(not(target_os = "wasi"))]
pub(super) fn apply_worker_priority(value: u32) {
    apply_worker_priority_with(value, set_worker_priority);
}

#[cfg(not(target_os = "wasi"))]
fn apply_worker_priority_with(value: u32, apply: impl FnOnce(u32) -> io::Result<()>) {
    if let Err(error) = apply(value) {
        eprintln!("warning: cannot apply ZARLIB_CPU_PRIORITY to worker thread: {error}");
    }
}

#[cfg(target_os = "linux")]
fn set_worker_priority(value: u32) -> io::Result<()> {
    // On Linux PRIO_PROCESS with who=0 addresses the calling thread.
    unsafe {
        *libc::__errno_location() = 0;
        let current = libc::getpriority(libc::PRIO_PROCESS, 0);
        if current == -1 && *libc::__errno_location() != 0 {
            return Err(io::Error::last_os_error());
        }
        let target = current.saturating_add(value.min(39) as i32).min(19);
        if libc::setpriority(libc::PRIO_PROCESS, 0, target) == -1 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn set_worker_priority(_value: u32) -> io::Result<()> {
    if unsafe { libc::setpriority(libc::PRIO_DARWIN_THREAD, 0, libc::PRIO_DARWIN_BG) } == -1 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(windows)]
fn set_worker_priority(value: u32) -> io::Result<()> {
    use windows_sys::Win32::System::Threading::{
        GetCurrentThread, GetThreadPriority, SetThreadPriority,
    };

    unsafe {
        let thread = GetCurrentThread();
        adjust_windows_priority(GetThreadPriority(thread), value, |target| {
            SetThreadPriority(thread, target)
        })
    }
}

#[cfg(windows)]
fn adjust_windows_priority(
    current: i32,
    value: u32,
    set_priority: impl FnOnce(i32) -> i32,
) -> io::Result<()> {
    use windows_sys::Win32::System::Threading::{
        THREAD_PRIORITY_IDLE, THREAD_PRIORITY_LOWEST, THREAD_PRIORITY_TIME_CRITICAL,
    };
    use windows_sys::Win32::System::WindowsProgramming::THREAD_PRIORITY_ERROR_RETURN;

    if current == THREAD_PRIORITY_ERROR_RETURN as i32 {
        return Err(io::Error::last_os_error());
    }
    if current == THREAD_PRIORITY_IDLE {
        return Ok(());
    }
    let current = if current == THREAD_PRIORITY_TIME_CRITICAL {
        2
    } else {
        current
    };
    let target = current
        .saturating_sub(value.min(4) as i32)
        .max(THREAD_PRIORITY_LOWEST);
    if set_priority(target) == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(all(
    not(target_os = "wasi"),
    not(any(target_os = "linux", target_os = "macos", windows))
))]
fn set_worker_priority(_value: u32) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "unsupported platform",
    ))
}

#[cfg(not(target_os = "wasi"))]
pub(super) fn worker_pool(
    workers: usize,
    name: &'static str,
    priority: Option<u32>,
) -> Result<rayon::ThreadPool, rayon::ThreadPoolBuildError> {
    rayon::ThreadPoolBuilder::new()
        .num_threads(workers)
        .thread_name(move |index| format!("{name}-{index}"))
        .start_handler(move |_| {
            if let Some(priority) = priority {
                apply_worker_priority(priority);
            }
        })
        .build()
}

#[cfg(all(test, not(target_os = "wasi")))]
mod tests {
    use super::*;

    #[test]
    fn resolves_priority_override_and_environment_values() {
        let _ = worker_priority();
        let expected = supported_priority_for_platform(
            3,
            cfg!(any(target_os = "linux", target_os = "macos", windows)),
        );
        assert_eq!(resolve_priority(Some(3), || Ok("8".to_owned())), expected);
        assert_eq!(
            resolve_priority(None, || Ok("5".to_owned())),
            supported_priority_for_platform(
                5,
                cfg!(any(target_os = "linux", target_os = "macos", windows))
            )
        );
        assert_eq!(resolve_priority(None, || Ok("0".to_owned())), None);
        assert_eq!(resolve_priority(None, || Ok("invalid".to_owned())), None);
        assert_eq!(
            resolve_priority(None, || Err(std::env::VarError::NotPresent)),
            None
        );
        assert_eq!(
            resolve_priority(None, || Err(std::env::VarError::NotUnicode(
                std::ffi::OsString::from("invalid"),
            ))),
            None
        );
        assert_eq!(supported_priority_for_platform(1, false), None);
    }

    #[test]
    fn priority_application_handles_setter_failure() {
        apply_worker_priority_with(4, |_| Ok(()));
        let mut applied = None;
        apply_worker_priority_with(4, |value| {
            applied = Some(value);
            Err(io::Error::other("test failure"))
        });
        assert_eq!(applied, Some(4));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn priority_pool_lowers_workers_without_changing_caller() {
        let caller_priority = unsafe { libc::getpriority(libc::PRIO_PROCESS, 0) };
        let pool = worker_pool(2, "priority-test", Some(5)).unwrap();
        let worker_priority = pool.install(|| unsafe { libc::getpriority(libc::PRIO_PROCESS, 0) });
        assert_eq!(worker_priority, (caller_priority + 5).min(19));
        assert_eq!(
            unsafe { libc::getpriority(libc::PRIO_PROCESS, 0) },
            caller_priority
        );
    }

    #[cfg(windows)]
    #[test]
    fn windows_priority_adjustment_handles_special_values_and_failures() {
        use windows_sys::Win32::System::Threading::{
            THREAD_PRIORITY_IDLE, THREAD_PRIORITY_LOWEST, THREAD_PRIORITY_TIME_CRITICAL,
        };
        use windows_sys::Win32::System::WindowsProgramming::THREAD_PRIORITY_ERROR_RETURN;

        assert!(adjust_windows_priority(THREAD_PRIORITY_ERROR_RETURN as i32, 1, |_| 1).is_err());
        assert!(adjust_windows_priority(THREAD_PRIORITY_IDLE, 1, |_| 0).is_ok());

        let mut target = None;
        assert!(
            adjust_windows_priority(THREAD_PRIORITY_TIME_CRITICAL, 1, |value| {
                target = Some(value);
                1
            })
            .is_ok()
        );
        assert_eq!(target, Some(1));

        let mut target = None;
        assert!(
            adjust_windows_priority(0, u32::MAX, |value| {
                target = Some(value);
                0
            })
            .is_err()
        );
        assert_eq!(target, Some(THREAD_PRIORITY_LOWEST));
    }

    #[cfg(windows)]
    #[test]
    fn priority_pool_lowers_windows_workers() {
        use windows_sys::Win32::System::Threading::{
            GetCurrentThread, GetThreadPriority, THREAD_PRIORITY_NORMAL,
        };

        let pool = worker_pool(2, "priority-test", Some(1)).unwrap();
        let priorities = pool.broadcast(|_| unsafe { GetThreadPriority(GetCurrentThread()) });
        assert_eq!(priorities.len(), 2);
        assert!(
            priorities
                .iter()
                .all(|priority| *priority < THREAD_PRIORITY_NORMAL)
        );

        let default_pool = worker_pool(1, "priority-default", None).unwrap();
        assert_eq!(default_pool.install(rayon::current_thread_index), Some(0));
    }

    #[cfg(windows)]
    #[test]
    fn windows_priority_wrappers_apply_to_an_isolated_thread() {
        assert_eq!(supported_priority(1), Some(1));
        std::thread::spawn(|| {
            set_worker_priority(1).unwrap();
            apply_worker_priority(1);
        })
        .join()
        .unwrap();
    }
}
