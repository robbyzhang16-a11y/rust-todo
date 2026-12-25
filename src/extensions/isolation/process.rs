//! Own the isolated worker and ensure process-tree cleanup, even on cancellation.
use std::{
    io,
    process::{Child, Command, Stdio},
};
pub(super) const WORKER_FLAG: &str = "--mcp-worker";
pub(super) const PORT_ENV: &str = "RUST_TODO_PRIVATE_WORKER_PORT";
pub(super) const TOKEN_ENV: &str = "RUST_TODO_PRIVATE_WORKER_TOKEN";

pub(super) struct WorkerProcess {
    child: Child,
    // A raw Win32 HANDLE stored as usize keeps ownership explicit and permits
    // the guard to move with Tokio futures; it is never shared or duplicated.
    #[cfg(windows)]
    job: usize,
}
impl WorkerProcess {
    pub(super) fn spawn(port: u16, token: &str) -> io::Result<Self> {
        let mut command = Command::new(std::env::current_exe()?);
        #[cfg(not(test))]
        command.arg(WORKER_FLAG);
        // In unit tests the current executable is the libtest binary. The
        // exact test entry runs the real production worker protocol.
        #[cfg(test)]
        command.args([
            "--ignored",
            "--exact",
            "extensions::isolation::tests::isolated_worker_entrypoint",
            "--nocapture",
        ]);
        command
            .env(PORT_ENV, port.to_string())
            .env(TOKEN_ENV, token)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x08000000); // CREATE_NO_WINDOW
        }
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            command.process_group(0);
        }
        // Worker performs no external I/O until it receives our authenticated
        // Open request. Assign the whole process tree to our Job before that.
        #[cfg(windows)]
        let job = Job::new()?;
        let child = command.spawn()?;
        #[cfg(windows)]
        let mut child = child;
        #[cfg(windows)]
        if let Err(error) = job.assign(&child) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(error);
        }
        Ok(Self {
            child,
            #[cfg(windows)]
            job: job.into_handle(),
        })
    }
    pub(super) fn id(&self) -> u32 {
        self.child.id()
    }
    pub(super) fn exit_code(&mut self) -> Option<String> {
        // EOF can arrive milliseconds before the crash's exit code. A short
        // wait on Windows captures the actual native status where possible.
        // On Unix retain the unreaped leader until Drop kills its group.
        #[cfg(windows)]
        {
            use std::os::windows::io::AsRawHandle;
            use windows_sys::Win32::System::Threading::WaitForSingleObject;
            unsafe {
                WaitForSingleObject(self.child.as_raw_handle() as _, 75);
            }
            self.child
                .try_wait()
                .ok()
                .flatten()
                .and_then(|s| s.code())
                .map(|c| format!("0x{:08X}", c as u32))
        }
        #[cfg(not(windows))]
        {
            None
        }
    }
}
impl Drop for WorkerProcess {
    fn drop(&mut self) {
        #[cfg(windows)]
        unsafe {
            // Kill-on-close covers the worker and descendants on both normal
            // cancellation and unexpected parent termination. The handle is
            // non-inheritable, so no child can keep the Job alive.
            windows_sys::Win32::Foundation::CloseHandle(self.job as _);
        }
        #[cfg(unix)]
        unsafe {
            // A separate group keeps unrelated local processes untouched.
            // The unreaped leader ID cannot have been recycled.
            unsafe extern "C" {
                fn kill(pid: i32, signal: i32) -> i32;
            }
            if let Ok(pid) = i32::try_from(self.child.id()) {
                let _ = kill(-pid, 9);
            }
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(windows)]
struct Job(windows_sys::Win32::Foundation::HANDLE);
#[cfg(windows)]
impl Job {
    fn new() -> io::Result<Self> {
        use windows_sys::Win32::System::JobObjects::{
            CreateJobObjectW, JobObjectExtendedLimitInformation, SetInformationJobObject,
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        };
        let job = Self(unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) });
        if job.0.is_null() {
            return Err(io::Error::last_os_error());
        }
        let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let ok = unsafe {
            SetInformationJobObject(
                job.0,
                JobObjectExtendedLimitInformation,
                (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(job)
    }
    fn assign(&self, child: &Child) -> io::Result<()> {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::System::JobObjects::AssignProcessToJobObject;
        if unsafe { AssignProcessToJobObject(self.0, child.as_raw_handle() as _) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
    fn into_handle(self) -> usize {
        let h = self.0 as usize;
        std::mem::forget(self);
        h
    }
}
#[cfg(windows)]
impl Drop for Job {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                windows_sys::Win32::Foundation::CloseHandle(self.0);
            }
        }
    }
}

pub(super) fn random_token() -> io::Result<String> {
    let mut bytes = [0u8; 32];
    #[cfg(windows)]
    {
        use windows_sys::Win32::Security::Cryptography::{
            BCryptGenRandom, BCRYPT_USE_SYSTEM_PREFERRED_RNG,
        };
        let result = unsafe {
            BCryptGenRandom(
                std::ptr::null_mut(),
                bytes.as_mut_ptr(),
                bytes.len() as u32,
                BCRYPT_USE_SYSTEM_PREFERRED_RNG,
            )
        };
        if result != 0 {
            return Err(io::Error::other("OS random generation failed"));
        }
    }
    #[cfg(unix)]
    {
        use std::io::Read;
        std::fs::File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    }
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}
