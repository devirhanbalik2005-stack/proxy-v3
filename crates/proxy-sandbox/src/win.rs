//! Einzige Stelle mit `unsafe` in `proxy-sandbox` (ADR-006, Freigabe PE-4).
//!
//! Gekapselt sind genau drei Windows-Aufrufe, die die Standardbibliothek nicht anbietet:
//!
//! 1. Job Object mit `KILL_ON_JOB_CLOSE` anlegen (`CreateJobObjectW`, `SetInformationJobObject`)
//! 2. den Broker-Prozess diesem Job zuordnen (`AssignProcessToJobObject`)
//! 3. die PID des Pipe-Servers lesen (`GetNamedPipeServerProcessId`)
//!
//! Jede `unsafe`-Stelle nennt ihre Voraussetzungen (SAFETY). Nach aussen gibt es nur sichere
//! Funktionen; Handles gehoeren `JobObjekt` und werden in `Drop` genau einmal geschlossen.
#![allow(unsafe_code)]

use std::fs::File;
use std::io;
use std::os::windows::io::AsRawHandle;
use std::process::Child;

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
    SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};
use windows_sys::Win32::System::Pipes::GetNamedPipeServerProcessId;

/// Job Object, das beim Schliessen alle zugeordneten Prozesse beendet (PE-1: der Broker lebt
/// nicht laenger als das Harness, auch wenn das Harness abstuerzt).
pub(crate) struct JobObjekt {
    handle: HANDLE,
}

// SAFETY: Ein Job-Handle ist ein Kernel-Handle ohne Thread-Bindung; JobObjekt gibt keinen Zugriff
// auf geteilten veraenderlichen Zustand.
unsafe impl Send for JobObjekt {}

impl JobObjekt {
    pub(crate) fn neu() -> io::Result<Self> {
        // SAFETY: Beide Zeiger duerfen NULL sein (Standard-Sicherheit, kein Name). Rueckgabe NULL
        // bedeutet Fehler und wird geprueft.
        let handle = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
        if handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        let job = Self { handle };
        // SAFETY: Die Struktur besteht nur aus Ganzzahlen; Null ist ein gueltiger Anfangswert.
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
        info.BasicLimitInformation.LimitFlags =
            JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION;
        // SAFETY: handle ist ein gueltiges Job-Handle (oben geprueft). Zeiger und Laenge beschreiben
        // genau die lokale Struktur `info`, die waehrend des Aufrufs lebt.
        let ok = unsafe {
            SetInformationJobObject(
                job.handle,
                JobObjectExtendedLimitInformation,
                (&info as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(job)
    }

    /// Ordnet den Kindprozess dem Job zu.
    pub(crate) fn zuordnen(&self, kind: &Child) -> io::Result<()> {
        // SAFETY: self.handle ist gueltig, solange self lebt. Der Prozess-Handle gehoert `kind`
        // und bleibt waehrend des Aufrufs gueltig (geliehene Referenz); er wird nicht geschlossen.
        let ok = unsafe { AssignProcessToJobObject(self.handle, kind.as_raw_handle() as HANDLE) };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}

impl Drop for JobObjekt {
    fn drop(&mut self) {
        // SAFETY: handle stammt aus CreateJobObjectW, ist nicht NULL und wird nur hier, genau
        // einmal, geschlossen. Folge: KILL_ON_JOB_CLOSE beendet alle Prozesse des Jobs.
        unsafe {
            CloseHandle(self.handle);
        }
    }
}

/// PID des Prozesses, der die Pipe anbietet.
pub(crate) fn pipe_server_pid(pipe: &File) -> io::Result<u32> {
    let mut pid: u32 = 0;
    // SAFETY: Der Handle gehoert `pipe` und bleibt waehrend des Aufrufs gueltig; `pid` ist ein
    // lokaler, beschreibbarer u32.
    let ok = unsafe { GetNamedPipeServerProcessId(pipe.as_raw_handle() as HANDLE, &mut pid) };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(pid)
}
