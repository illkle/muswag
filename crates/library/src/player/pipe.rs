//! mpv sends events and accepts commands on one Windows named pipe. With
//! synchronous handles a pending read can block even a cloned handle's writes.
//! Keep one overlapped operation per direction, each with its own event.
use std::{
    fs::{File, OpenOptions},
    io::{self, Read, Write},
    os::windows::{
        fs::OpenOptionsExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    ptr,
};
use windows_sys::Win32::{
    Foundation::{ERROR_IO_PENDING, HANDLE},
    Storage::FileSystem::{FILE_FLAG_OVERLAPPED, ReadFile, WriteFile},
    System::{
        IO::{CancelIoEx, GetOverlappedResult, GetOverlappedResultEx, OVERLAPPED},
        Threading::{CreateEventW, INFINITE},
    },
};

pub(super) struct Pipe {
    file: File,
    event: OwnedHandle,
}

impl Pipe {
    pub(super) fn connect(name: &str) -> io::Result<Self> {
        Self::new(
            OpenOptions::new()
                .read(true)
                .write(true)
                .custom_flags(FILE_FLAG_OVERLAPPED)
                .open(name)?,
        )
    }

    pub(super) fn try_clone(&self) -> io::Result<Self> {
        Self::new(self.file.try_clone()?)
    }

    fn new(file: File) -> io::Result<Self> {
        // SAFETY: unnamed manual-reset event with default security attributes.
        let raw = unsafe { CreateEventW(ptr::null(), 1, 0, ptr::null()) };
        if raw.is_null() {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: the successful call transfers exclusive ownership.
        let event = unsafe { OwnedHandle::from_raw_handle(raw) };
        Ok(Self { file, event })
    }

    fn transfer(
        &mut self,
        timeout: u32,
        start: impl FnOnce(HANDLE, *mut OVERLAPPED) -> i32,
    ) -> io::Result<usize> {
        let handle = self.file.as_raw_handle();
        let mut operation = OVERLAPPED {
            hEvent: self.event.as_raw_handle(),
            ..Default::default()
        };
        let op = ptr::addr_of_mut!(operation);
        if start(handle, op) == 0 {
            let error = io::Error::last_os_error();
            if error.raw_os_error() != Some(ERROR_IO_PENDING as i32) {
                return Err(error);
            }
        }
        let mut bytes = 0;
        // SAFETY: both handles, the operation and the caller's buffer stay
        // live until completion, including on timeout or a broken pipe.
        unsafe {
            if GetOverlappedResultEx(handle, op, &mut bytes, timeout, 0) == 0 {
                let error = io::Error::last_os_error();
                CancelIoEx(handle, op);
                GetOverlappedResult(handle, op, &mut bytes, 1);
                return Err(error);
            }
        }
        Ok(bytes as usize)
    }
}

impl Read for Pipe {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let len = buf.len().min(u32::MAX as usize) as u32;
        // SAFETY: transfer waits for the read before releasing the mutable buffer.
        self.transfer(INFINITE, |h, op| unsafe {
            ReadFile(h, buf.as_mut_ptr(), len, ptr::null_mut(), op)
        })
    }
}

impl Write for Pipe {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let len = buf.len().min(u32::MAX as usize) as u32;
        // SAFETY: transfer retains the buffer for the entire write.
        self.transfer(2000, |h, op| unsafe {
            WriteFile(h, buf.as_ptr(), len, ptr::null_mut(), op)
        })
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
