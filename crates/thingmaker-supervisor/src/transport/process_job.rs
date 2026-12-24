//! A Windows job that holds a process and everything it starts, so the whole
//! tree can be ended for certain. Closing the last handle, which a crash of
//! ThingMaker also does, ends the tree too. Elsewhere it holds nothing.
use std::time::Duration;

#[cfg(windows)]
mod windows {
    use std::{io, os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle, RawHandle}};
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOBOBJECT_BASIC_ACCOUNTING_INFORMATION,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectBasicAccountingInformation, JobObjectExtendedLimitInformation,
        QueryInformationJobObject, SetInformationJobObject, TerminateJobObject,
    };

    pub struct Job(OwnedHandle);

    fn check(ok: i32) -> io::Result<()> {
        if ok == 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
    }

    impl Job {
        pub fn new() -> io::Result<Self> {
            // SAFETY: an unnamed, non-inheritable job; its handle is owned here.
            let raw = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
            if raw.is_null() { return Err(io::Error::last_os_error()); }
            let job = Self(unsafe { OwnedHandle::from_raw_handle(raw) });
            let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            // SAFETY: the pointer and size describe `limits`.
            check(unsafe { SetInformationJobObject(job.0.as_raw_handle(), JobObjectExtendedLimitInformation, (&raw const limits).cast(), size_of_val(&limits) as u32) })?;
            Ok(job)
        }

        pub fn assign(&self, process: RawHandle) -> io::Result<()> {
            // SAFETY: both handles are live for the call.
            check(unsafe { AssignProcessToJobObject(self.0.as_raw_handle(), process) })
        }

        pub fn terminate(&self) -> io::Result<()> {
            // SAFETY: the job handle is live.
            check(unsafe { TerminateJobObject(self.0.as_raw_handle(), 1) })
        }

        pub fn active(&self) -> io::Result<u32> {
            let mut info = JOBOBJECT_BASIC_ACCOUNTING_INFORMATION::default();
            // SAFETY: the pointer and size describe `info`.
            check(unsafe { QueryInformationJobObject(self.0.as_raw_handle(), JobObjectBasicAccountingInformation, (&raw mut info).cast(), size_of_val(&info) as u32, std::ptr::null_mut()) })?;
            Ok(info.ActiveProcesses)
        }
    }
}

pub struct ProcessJob {
    #[cfg(windows)]
    job: windows::Job,
}

impl ProcessJob {
    pub fn new() -> std::io::Result<Self> {
        Ok(Self { #[cfg(windows)] job: windows::Job::new()? })
    }

    #[cfg(windows)]
    pub fn assign(&self, process: std::os::windows::io::RawHandle) -> std::io::Result<()> {
        self.job.assign(process)
    }

    /// Ends every process in the job and waits for them to be gone. `false`
    /// when some still are not.
    pub fn end(&self, wait: Duration) -> bool {
        #[cfg(windows)]
        {
            let deadline = std::time::Instant::now() + wait;
            let _ = self.job.terminate();
            loop {
                if self.job.active().is_ok_and(|count| count == 0) { return true; }
                if std::time::Instant::now() >= deadline { return false; }
                std::thread::sleep(Duration::from_millis(25));
            }
        }
        #[cfg(not(windows))]
        { let _ = wait; true }
    }
}
