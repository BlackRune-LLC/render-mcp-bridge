use std::io;
use std::mem::size_of;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::os::windows::process::CommandExt;
use std::process::{Child, Command};

use windows::Win32::Foundation::{DUPLICATE_SAME_ACCESS, DuplicateHandle, HANDLE};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
};
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOBOBJECT_BASIC_ACCOUNTING_INFORMATION,
    JobObjectBasicAccountingInformation, QueryInformationJobObject, TerminateJobObject,
};
use windows::Win32::System::Threading::{
    CREATE_NO_WINDOW, CREATE_SUSPENDED, GetCurrentProcess, OpenThread, ResumeThread,
    THREAD_SUSPEND_RESUME,
};
use windows::core::PCWSTR;

pub(super) struct Job(OwnedHandle);

fn own(handle: HANDLE) -> OwnedHandle {
    unsafe { OwnedHandle::from_raw_handle(handle.0) }
}

impl Job {
    pub(super) fn spawn(command: &mut Command) -> io::Result<(Child, Self)> {
        let job = Self(own(unsafe { CreateJobObjectW(None, PCWSTR::null()) }?));
        let mut child = command
            .creation_flags(CREATE_NO_WINDOW.0 | CREATE_SUSPENDED.0)
            .spawn()?;
        // No child code can run or start descendants before assignment.
        let assigned =
            unsafe { AssignProcessToJobObject(job.handle(), HANDLE(child.as_raw_handle())) };
        if let Err(error) = assigned
            .map_err(io::Error::from)
            .and_then(|()| resume(child.id()))
        {
            let _ = child.kill();
            let _ = child.wait();
            return Err(error);
        }
        Ok((child, job))
    }

    fn handle(&self) -> HANDLE {
        HANDLE(self.0.as_raw_handle())
    }

    pub(super) fn is_running(&self) -> bool {
        let mut accounting = JOBOBJECT_BASIC_ACCOUNTING_INFORMATION::default();
        let result = unsafe {
            QueryInformationJobObject(
                Some(self.handle()),
                JobObjectBasicAccountingInformation,
                (&mut accounting as *mut JOBOBJECT_BASIC_ACCOUNTING_INFORMATION).cast(),
                size_of::<JOBOBJECT_BASIC_ACCOUNTING_INFORMATION>() as u32,
                None,
            )
        };
        result.is_err() || accounting.ActiveProcesses != 0
    }

    pub(super) fn terminate(&self) -> io::Result<()> {
        unsafe { TerminateJobObject(self.handle(), 1) }.map_err(io::Error::from)
    }

    pub(super) fn detach(&self, child: &Child) -> io::Result<()> {
        if let Some(stdin) = &child.stdin {
            // Keep the writer alive in the launcher until it exits, as the
            // managed Python server treats EOF as a shutdown signal.
            let mut writer = HANDLE::default();
            unsafe {
                DuplicateHandle(
                    GetCurrentProcess(),
                    HANDLE(stdin.as_raw_handle()),
                    HANDLE(child.as_raw_handle()),
                    &mut writer,
                    0,
                    false,
                    DUPLICATE_SAME_ACCESS,
                )?;
            }
        }
        Ok(())
    }
}

fn resume(pid: u32) -> io::Result<()> {
    let snapshot = own(unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) }?);
    let snapshot = HANDLE(snapshot.as_raw_handle());
    let mut entry = THREADENTRY32 {
        dwSize: size_of::<THREADENTRY32>() as u32,
        ..Default::default()
    };
    unsafe {
        Thread32First(snapshot, &mut entry)?;
        loop {
            if entry.th32OwnerProcessID == pid {
                let thread = own(OpenThread(
                    THREAD_SUSPEND_RESUME,
                    false,
                    entry.th32ThreadID,
                )?);
                return if ResumeThread(HANDLE(thread.as_raw_handle())) == u32::MAX {
                    Err(io::Error::last_os_error())
                } else {
                    Ok(())
                };
            }
            entry.dwSize = size_of::<THREADENTRY32>() as u32;
            Thread32Next(snapshot, &mut entry)?;
        }
    }
}
