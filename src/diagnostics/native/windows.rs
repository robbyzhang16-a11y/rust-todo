use super::{event_summary, prune, DUMP_PREFIX, MAX_DUMP_BYTES, MAX_EVENTS_BYTES};
use std::{
    fs::{self, OpenOptions},
    io,
    os::windows::io::AsRawHandle,
    path::{Path, PathBuf},
    ptr,
    sync::atomic::{AtomicU32, AtomicUsize, Ordering},
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0},
    System::{
        Diagnostics::Debug::{
            MiniDumpFilterMemory, MiniDumpFilterModulePaths, MiniDumpNormal, MiniDumpWriteDump,
            SetUnhandledExceptionFilter, EXCEPTION_CONTINUE_SEARCH, EXCEPTION_POINTERS,
            MINIDUMP_EXCEPTION_INFORMATION,
        },
        EventLog::{
            EvtClose, EvtNext, EvtQuery, EvtQueryChannelPath, EvtQueryReverseDirection, EvtRender,
            EvtRenderEventXml, EVT_HANDLE,
        },
        Threading::{
            CreateEventW, GetCurrentProcess, GetCurrentProcessId, GetCurrentThreadId, SetEvent,
            WaitForSingleObject, INFINITE,
        },
    },
};

// The filter never allocates, takes a Rust lock, or unwinds. A dedicated
// worker is initialized before we register it. Only the first crashing
// thread may signal that worker; every thread ultimately continues to the
// system's handler, so Windows Error Reporting still applies.
static REQUEST: AtomicUsize = AtomicUsize::new(0);
static DONE: AtomicUsize = AtomicUsize::new(0);
static POINTERS: AtomicUsize = AtomicUsize::new(0);
static THREAD_ID: AtomicU32 = AtomicU32::new(0);
static WORKER_ID: AtomicU32 = AtomicU32::new(0);
const FILTER_WAIT_MS: u32 = 8_000;

unsafe extern "system" fn unhandled(exception: *const EXCEPTION_POINTERS) -> i32 {
    if exception.is_null() || GetCurrentThreadId() == WORKER_ID.load(Ordering::Acquire) {
        return EXCEPTION_CONTINUE_SEARCH;
    }
    if POINTERS
        .compare_exchange(0, exception as usize, Ordering::AcqRel, Ordering::Acquire)
        .is_ok()
    {
        THREAD_ID.store(GetCurrentThreadId(), Ordering::Release);
        let request = REQUEST.load(Ordering::Acquire) as HANDLE;
        let done = DONE.load(Ordering::Acquire) as HANDLE;
        if !request.is_null() && !done.is_null() && SetEvent(request) != 0 {
            // The exception context belongs to the crashing thread; keep that
            // thread alive while DbgHelp copies it, but never hang indefinitely.
            WaitForSingleObject(done, FILTER_WAIT_MS);
        }
    }
    EXCEPTION_CONTINUE_SEARCH
}

pub(super) fn install_filter(dir: &Path) -> io::Result<()> {
    if REQUEST.load(Ordering::Acquire) != 0 {
        return Ok(());
    }
    // No named event, so another process cannot signal it by name.
    let request = unsafe { CreateEventW(ptr::null(), 0, 0, ptr::null()) };
    if request.is_null() {
        return Err(io::Error::last_os_error());
    }
    let done = unsafe { CreateEventW(ptr::null(), 1, 0, ptr::null()) };
    if done.is_null() {
        let err = io::Error::last_os_error();
        unsafe { CloseHandle(request) };
        return Err(err);
    }
    let request_id = request as usize;
    let done_id = done as usize;
    let dir = dir.to_path_buf();
    // Allocate paths and thread before any exception occurs.
    let name = format!(
        "{DUMP_PREFIX}{}-{}-{}",
        env!("CARGO_PKG_VERSION"),
        chrono::Utc::now().format("%Y%m%dT%H%M%S%.3f"),
        std::process::id()
    );
    let part = dir.join(format!("{name}.part"));
    let dest = dir.join(format!("{name}.dmp"));
    if let Err(error) = std::thread::Builder::new()
        .name("native-crash-dump".into())
        .spawn(move || {
            WORKER_ID.store(unsafe { GetCurrentThreadId() }, Ordering::Release);
            if unsafe { WaitForSingleObject(request_id as HANDLE, INFINITE) } == WAIT_OBJECT_0 {
                let pointer = POINTERS.load(Ordering::Acquire) as *mut EXCEPTION_POINTERS;
                let thread_id = THREAD_ID.load(Ordering::Acquire);
                if !pointer.is_null() {
                    dump(&part, &dest, pointer, thread_id);
                }
                // Let the dying process exit even if the dump couldn't be saved.
                unsafe { SetEvent(done_id as HANDLE) };
            }
        })
    {
        unsafe {
            CloseHandle(request);
            CloseHandle(done);
        }
        return Err(error);
    }
    REQUEST.store(request_id, Ordering::Release);
    DONE.store(done_id, Ordering::Release);
    // Handles/thread are process lifetime resources. The filter is registered
    // only after successful worker setup and doesn't change any OS setting.
    unsafe { SetUnhandledExceptionFilter(Some(unhandled)) };
    Ok(())
}

fn dump(part: &PathBuf, dest: &PathBuf, pointer: *mut EXCEPTION_POINTERS, thread_id: u32) {
    let Ok(file) = OpenOptions::new().write(true).create_new(true).open(part) else {
        return;
    };
    let exception = MINIDUMP_EXCEPTION_INFORMATION {
        ThreadId: thread_id,
        ExceptionPointers: pointer,
        ClientPointers: 0,
    };
    // Small stack/module/exception dump only. Do not request heap/full
    // memory or indirectly referenced memory. Filter extraneous memory and
    // module paths. Even filtered dumps are treated as private.
    let ok = unsafe {
        MiniDumpWriteDump(
            GetCurrentProcess(),
            GetCurrentProcessId(),
            file.as_raw_handle() as HANDLE,
            MiniDumpNormal | MiniDumpFilterMemory | MiniDumpFilterModulePaths,
            &exception,
            ptr::null(),
            ptr::null(),
        )
    } != 0;
    let bounded = file
        .metadata()
        .is_ok_and(|m| m.len() > 0 && m.len() <= MAX_DUMP_BYTES);
    drop(file);
    if ok && bounded && fs::rename(part, dest).is_ok() {
        if let Some(dir) = dest.parent() {
            prune(dir);
        }
    } else {
        let _ = fs::remove_file(part);
    }
}

struct Event(EVT_HANDLE);
impl Drop for Event {
    fn drop(&mut self) {
        unsafe { EvtClose(self.0) };
    }
}
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

pub(super) fn recent_events() -> io::Result<String> {
    // Narrow the local Application channel to only this executable's
    // Application Error and WER BEX64 records from the last 14 days.
    const QUERY: &str = "*[System[Provider[@Name='Application Error'] and (EventID=1000) and TimeCreated[timediff(@SystemTime) <= 1209600000]]] and *[EventData[Data[@Name='AppName']='rust-todo.exe']]";
    const WER_QUERY: &str = "*[System[Provider[@Name='Windows Error Reporting'] and (EventID=1001) and TimeCreated[timediff(@SystemTime) <= 1209600000]]] and *[EventData[Data[@Name='EventName']='BEX64' and Data[@Name='P1']='rust-todo.exe']]";
    let app = query_events(QUERY)?;
    let wer = query_events(WER_QUERY).unwrap_or_default();
    let mut lines: Vec<_> = app.lines().chain(wer.lines()).collect();
    lines.sort_unstable_by(|a, b| b.cmp(a));
    let result = lines.into_iter().take(32).collect::<Vec<_>>().join("\n");
    Ok(if result.is_empty() {
        result
    } else {
        format!("{result}\n")
    })
}

fn query_events(query: &str) -> io::Result<String> {
    let channel = wide("Application");
    let filter = wide(query);
    let query = unsafe {
        EvtQuery(
            0,
            channel.as_ptr(),
            filter.as_ptr(),
            EvtQueryChannelPath | EvtQueryReverseDirection,
        )
    };
    if query == 0 {
        return Err(io::Error::last_os_error());
    }
    let query = Event(query);
    let mut result = String::new();
    for _ in 0..16 {
        let mut handle = 0;
        let mut returned = 0;
        if unsafe { EvtNext(query.0, 1, &mut handle, 100, 0, &mut returned) } == 0 || returned != 1
        {
            break;
        }
        let event = Event(handle);
        if let Some(line) = render_event(&event).and_then(|xml| event_summary(&xml)) {
            if result.len() + line.len() > MAX_EVENTS_BYTES as usize {
                break;
            }
            result.push_str(&line);
        }
    }
    Ok(result)
}

fn render_event(event: &Event) -> Option<String> {
    let mut used = 0;
    let mut count = 0;
    unsafe {
        EvtRender(
            0,
            event.0,
            EvtRenderEventXml,
            0,
            ptr::null_mut(),
            &mut used,
            &mut count,
        )
    };
    if used == 0 || used > 128 * 1024 || used % 2 != 0 {
        return None;
    }
    let mut buffer = vec![0u16; (used / 2) as usize];
    let capacity_bytes = used;
    if unsafe {
        EvtRender(
            0,
            event.0,
            EvtRenderEventXml,
            capacity_bytes,
            buffer.as_mut_ptr().cast(),
            &mut used,
            &mut count,
        )
    } == 0
        || used > capacity_bytes
        || used % 2 != 0
    {
        return None;
    }
    let len = (used / 2) as usize;
    let xml = &buffer[..len];
    Some(String::from_utf16_lossy(
        xml.strip_suffix(&[0]).unwrap_or(xml),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        process::{Command, Stdio},
        thread,
        time::{Duration, Instant},
    };
    const TEST_EXCEPTION: u32 = 0xe0421001;
    const TEST_DIR_ENV: &str = "RUST_TODO_NATIVE_CRASH_TEST_DIR";

    unsafe extern "system" fn faulting_thread(_: *mut std::ffi::c_void) -> u32 {
        use windows_sys::Win32::System::Diagnostics::Debug::RaiseException;
        RaiseException(TEST_EXCEPTION, 1, 0, ptr::null());
        0
    }

    // This test is invoked only in a child test process. Never fault the
    // normal application or test runner, and never use a real data directory.
    #[test]
    #[ignore = "intentional exception in isolated child of native_dump_has_exception_stream"]
    fn native_dump_child() {
        let Some(dir) = std::env::var_os(TEST_DIR_ENV) else {
            return;
        };
        let dir = PathBuf::from(dir);
        install_filter(&dir).unwrap();
        unsafe {
            use windows_sys::Win32::System::{
                Diagnostics::Debug::{SetErrorMode, SEM_NOGPFAULTERRORBOX},
                Threading::CreateThread,
            };
            SetErrorMode(SEM_NOGPFAULTERRORBOX);
            // Use a native thread to avoid the Rust test framework's panic
            // catcher/foreign unwind boundary on its own managed thread.
            let thread = CreateThread(
                ptr::null(),
                0,
                Some(faulting_thread),
                ptr::null(),
                0,
                ptr::null_mut(),
            );
            assert!(!thread.is_null());
            WaitForSingleObject(thread, 15_000);
            CloseHandle(thread);
        }
        panic!("native exception should terminate the child");
    }

    #[test]
    fn native_dump_has_exception_stream() {
        let dir = tempfile::tempdir().unwrap();
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args([
                "--ignored",
                "--exact",
                "diagnostics::native::windows::tests::native_dump_child",
                "--nocapture",
            ])
            .env(TEST_DIR_ENV, dir.path())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let started = Instant::now();
        let status = loop {
            if let Some(status) = child.try_wait().unwrap() {
                break status;
            }
            if started.elapsed() >= Duration::from_secs(20) {
                let _ = child.kill();
                break child.wait().unwrap();
            }
            thread::sleep(Duration::from_millis(50));
        };
        assert!(
            !status.success(),
            "native crash child returned successfully"
        );
        let dumps = super::super::dump_files(dir.path());
        assert_eq!(dumps.len(), 1, "missing or incomplete crash dump");
        let bytes = fs::read(&dumps[0].0).unwrap();
        assert!(bytes.starts_with(b"MDMP"));
        let read_u32 = |offset: usize| {
            bytes
                .get(offset..offset.checked_add(4)?)
                .map(|b| u32::from_le_bytes(b.try_into().unwrap()))
        };
        let count = read_u32(8).unwrap() as usize;
        let directory = read_u32(12).unwrap() as usize;
        let mut code = None;
        for i in 0..count.min(1024) {
            let stream = directory + i * 12;
            // ExceptionStream (6): thread ID, alignment, exception record.
            if read_u32(stream) == Some(6) {
                let rva = read_u32(stream + 8).unwrap() as usize;
                code = read_u32(rva + 8);
                break;
            }
        }
        assert_eq!(code, Some(TEST_EXCEPTION));
    }
}
