//! Rune's fast exit skips Drop and mpv's Windows IPC server stays alive when
//! the client disconnects. A private job ties each player to this process.
use std::{
    io,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    process::Child,
    ptr,
};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
    SetInformationJobObject,
};

pub(super) fn create() -> io::Result<OwnedHandle> {
    // SAFETY: null arguments create an unnamed job with a non-inheritable handle.
    let raw = unsafe { CreateJobObjectW(ptr::null(), ptr::null()) };
    if raw.is_null() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the successful call transfers sole ownership of the handle.
    let job = unsafe { OwnedHandle::from_raw_handle(raw) };
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    // SAFETY: the buffer matches the information class and outlives the call.
    if unsafe {
        SetInformationJobObject(
            job.as_raw_handle(),
            JobObjectExtendedLimitInformation,
            ptr::from_ref(&limits).cast(),
            size_of_val(&limits) as u32,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(job)
}

pub(super) fn assign(job: &OwnedHandle, child: &Child) -> io::Result<()> {
    // SAFETY: both handles remain open for the duration of the call.
    if unsafe { AssignProcessToJobObject(job.as_raw_handle(), child.as_raw_handle()) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[test]
fn closing_the_job_stops_the_child_without_player_drop() -> io::Result<()> {
    use std::process::{Command, Stdio};
    use windows_sys::Win32::{Foundation::WAIT_OBJECT_0, System::Threading::WaitForSingleObject};

    let job = create()?;
    // Keep stdin open so the shell would otherwise stay alive waiting for input.
    let mut child = Command::new("cmd.exe")
        .args(["/D", "/Q", "/K"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()?;
    assign(&job, &child)?;
    assert!(child.try_wait()?.is_none());
    drop(job);
    // SAFETY: the child owns the process handle throughout the bounded wait.
    let result = unsafe { WaitForSingleObject(child.as_raw_handle(), 5000) };
    assert_eq!(result, WAIT_OBJECT_0);
    child.wait()?;
    Ok(())
}
