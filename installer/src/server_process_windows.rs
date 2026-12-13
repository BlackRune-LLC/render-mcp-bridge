use std::io::{self, BufRead, Write};
use std::mem::size_of;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::os::windows::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use windows::Win32::Foundation::{
    DUPLICATE_SAME_ACCESS, DuplicateHandle, FILETIME, HANDLE, HLOCAL, LocalFree,
};
use windows::Win32::Security::Cryptography::{
    CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
};
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_BASIC_ACCOUNTING_INFORMATION, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JobObjectBasicAccountingInformation, JobObjectExtendedLimitInformation,
    QueryInformationJobObject, SetInformationJobObject, TerminateJobObject,
};
use windows::Win32::System::Threading::{
    CREATE_NO_WINDOW, CREATE_SUSPENDED, GetCurrentProcess, GetProcessTimes, OpenProcess,
    OpenThread, PROCESS_DUP_HANDLE, PROCESS_QUERY_LIMITED_INFORMATION, ResumeThread,
    THREAD_SUSPEND_RESUME,
};
use windows::core::PCWSTR;

pub(super) struct Job {
    handle: OwnedHandle,
    keeper: Option<JobKeeper>,
}

#[derive(Clone, Copy, Serialize, Deserialize)]
pub(crate) struct JobKeeper {
    pid: u32,
    created: u64,
    handle: usize,
}

pub(crate) const HOLD_JOB: &str = "--hold-detached-job";
const QUERY_AND_TERMINATE_JOB: u32 = 0x0004 | 0x0008;

fn own(handle: HANDLE) -> OwnedHandle {
    unsafe { OwnedHandle::from_raw_handle(handle.0) }
}

impl Job {
    pub(super) fn spawn(command: &mut Command) -> io::Result<(Child, Self)> {
        let job = Self {
            handle: own(unsafe { CreateJobObjectW(None, PCWSTR::null()) }?),
            keeper: None,
        };
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        unsafe {
            SetInformationJobObject(
                job.handle(),
                JobObjectExtendedLimitInformation,
                (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
        }?;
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
        HANDLE(self.handle.as_raw_handle())
    }

    pub(super) fn identity(&self) -> Option<JobKeeper> {
        self.keeper
    }

    pub(super) fn reopen(keeper: JobKeeper) -> Option<Self> {
        let process = own(unsafe {
            OpenProcess(
                PROCESS_DUP_HANDLE | PROCESS_QUERY_LIMITED_INFORMATION,
                false,
                keeper.pid,
            )
        }
        .ok()?);
        let process = HANDLE(process.as_raw_handle());
        // Holding this process handle pins its identity through duplication.
        // Only the original keeper can provide the original unnamed job.
        if process_created(process).ok()? != keeper.created {
            return None;
        }
        let mut handle = HANDLE::default();
        unsafe {
            DuplicateHandle(
                process,
                HANDLE(keeper.handle as _),
                GetCurrentProcess(),
                &mut handle,
                0,
                false,
                DUPLICATE_SAME_ACCESS,
            )
        }
        .ok()?;
        let job = Self {
            handle: own(handle),
            keeper: Some(keeper),
        };
        (job.active_processes().ok()? != 0).then_some(job)
    }

    pub(super) fn is_running(&self) -> bool {
        self.active_processes().map_or(true, |active| active != 0)
    }

    fn active_processes(&self) -> io::Result<u32> {
        let mut accounting = JOBOBJECT_BASIC_ACCOUNTING_INFORMATION::default();
        unsafe {
            QueryInformationJobObject(
                Some(self.handle()),
                JobObjectBasicAccountingInformation,
                (&mut accounting as *mut JOBOBJECT_BASIC_ACCOUNTING_INFORMATION).cast(),
                size_of::<JOBOBJECT_BASIC_ACCOUNTING_INFORMATION>() as u32,
                None,
            )
        }?;
        Ok(accounting.ActiveProcesses)
    }

    pub(super) fn terminate(&self) -> io::Result<()> {
        unsafe { TerminateJobObject(self.handle(), 1) }.map_err(io::Error::from)
    }

    pub(super) fn retain(&mut self) -> io::Result<()> {
        if self.keeper.is_some() {
            return Ok(());
        }
        let mut command = crate::setup::quiet_command(std::env::current_exe()?);
        #[cfg(not(test))]
        command.arg(HOLD_JOB);
        #[cfg(test)]
        command
            .args(["--exact", "server_lifecycle::tests::process_fixture"])
            .env("RB_JOB_KEEPER_FIXTURE", "1");
        let mut child = command.stdin(Stdio::piped()).spawn()?;
        let result = (|| {
            let process = HANDLE(child.as_raw_handle());
            let created = process_created(process)?;
            let mut handle = HANDLE::default();
            unsafe {
                DuplicateHandle(
                    GetCurrentProcess(),
                    self.handle(),
                    process,
                    &mut handle,
                    QUERY_AND_TERMINATE_JOB,
                    false,
                    Default::default(),
                )?;
            }
            let handle = handle.0 as usize;
            let mut input = child
                .stdin
                .take()
                .ok_or_else(|| io::Error::other("Missing job keeper pipe"))?;
            writeln!(input, "{handle}")?;
            Ok(JobKeeper {
                pid: child.id(),
                created,
                handle,
            })
        })();
        match result {
            Ok(keeper) => {
                self.keeper = Some(keeper);
                Ok(())
            }
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                Err(error)
            }
        }
    }
}

fn process_created(process: HANDLE) -> io::Result<u64> {
    let (mut created, mut exited, mut kernel, mut user) = (
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
    );
    unsafe { GetProcessTimes(process, &mut created, &mut exited, &mut kernel, &mut user) }?;
    Ok((u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime))
}

pub(crate) fn hold_detached_job() -> io::Result<()> {
    let mut line = String::new();
    io::stdin().lock().read_line(&mut line)?;
    let handle = line.trim().parse::<usize>().map_err(io::Error::other)?;
    let job = Job {
        handle: own(HANDLE(handle as _)),
        keeper: None,
    };
    while job.active_processes()? != 0 {
        std::thread::sleep(Duration::from_secs(1));
    }
    Ok(())
}

/// The ownership record can contain a private loopback control key. Protect
/// the whole record for this Windows user and bind it to the installation.
pub(crate) fn protect_recovery(
    directory: &std::path::Path,
    bytes: &[u8],
    encrypt: bool,
) -> io::Result<Vec<u8>> {
    use std::os::windows::ffi::OsStrExt;
    fn blob(bytes: &[u8]) -> io::Result<CRYPT_INTEGER_BLOB> {
        Ok(CRYPT_INTEGER_BLOB {
            cbData: u32::try_from(bytes.len()).map_err(io::Error::other)?,
            pbData: bytes.as_ptr().cast_mut(),
        })
    }
    let path = std::fs::canonicalize(directory)?;
    let entropy: Vec<u8> = path
        .as_os_str()
        .encode_wide()
        .flat_map(u16::to_le_bytes)
        .collect();
    let input = blob(bytes)?;
    let entropy = blob(&entropy)?;
    let mut output = CRYPT_INTEGER_BLOB::default();
    unsafe {
        if encrypt {
            CryptProtectData(
                &input,
                PCWSTR::null(),
                Some(&entropy),
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )?;
        } else {
            CryptUnprotectData(
                &input,
                None,
                Some(&entropy),
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )?;
        }
        if output.pbData.is_null() {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let result = std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
        let _ = LocalFree(Some(HLOCAL(output.pbData.cast())));
        Ok(result)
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
