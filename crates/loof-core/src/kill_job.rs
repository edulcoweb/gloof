//! A Job object that terminates its processes when it is closed: an auxiliary process placed in it
//! never outlives its owner, even when the core dies without a word.

use std::os::windows::io::AsRawHandle;

use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
    SetInformationJobObject, TerminateJobObject,
};

pub(crate) struct KillJob(HANDLE);

// The handle is only passed to the Job object functions, which any thread may call.
unsafe impl Send for KillJob {}
unsafe impl Sync for KillJob {}

impl KillJob {
    pub(crate) fn new() -> std::io::Result<Self> {
        let handle = unsafe { CreateJobObjectW(None, None) }.map_err(std::io::Error::other)?;
        let job = Self(handle);
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        unsafe {
            SetInformationJobObject(
                job.0,
                JobObjectExtendedLimitInformation,
                std::ptr::from_ref(&limits).cast(),
                std::mem::size_of_val(&limits) as u32,
            )
        }
        .map_err(std::io::Error::other)?;
        Ok(job)
    }

    pub(crate) fn assign(&self, child: &std::process::Child) -> std::io::Result<()> {
        let process = HANDLE(child.as_raw_handle());
        unsafe { AssignProcessToJobObject(self.0, process) }.map_err(std::io::Error::other)
    }

    pub(crate) fn terminate(&self) {
        let _ = unsafe { TerminateJobObject(self.0, 1) };
    }
}

impl Drop for KillJob {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}
