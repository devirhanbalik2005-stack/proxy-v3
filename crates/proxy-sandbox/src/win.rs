//! Einzige Stelle mit `unsafe` in `proxy-sandbox` (ADR-006, Freigabe PE-4).
//!
//! Gekapselt sind Windows-Aufrufe, die die Standardbibliothek nicht anbietet:
//!
//! 1. Job Object mit `KILL_ON_JOB_CLOSE` anlegen (`CreateJobObjectW`, `SetInformationJobObject`)
//! 2. den Broker-Prozess diesem Job zuordnen (`AssignProcessToJobObject`)
//! 3. die PID des Pipe-Servers lesen (`GetNamedPipeServerProcessId`)
//! 4. R-2 (Freigabe F-1, Nachtrag ADR-006): Besitzer und DACL eines geoeffneten Objekts lesen
//!    (`OpenProcessToken`, `GetTokenInformation`, `CreateWellKnownSid`, `GetSecurityInfo`,
//!    `GetAclInformation`, `GetAce`, `EqualSid`, `ConvertSidToStringSidW`, `LocalFree`). Nur
//!    lesend; die Regel steht in sicherem Code (`ablage::regel`).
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

// ---------------------------------------------------------------------------------------------
// R-2 (Freigabe F-1): Besitzer und DACL eines geoeffneten Objekts lesen. Nur lesende Aufrufe; die
// Regel selbst steht in sicherem Code (`ablage::regel`).
// ---------------------------------------------------------------------------------------------

use std::ptr::null_mut;

use windows_sys::Win32::Foundation::{LocalFree, ERROR_SUCCESS};
use windows_sys::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, GetSecurityInfo,
    SDDL_REVISION_1, SE_FILE_OBJECT,
};
use windows_sys::Win32::Security::{
    AclSizeInformation, CreateWellKnownSid, EqualSid, GetAce, GetAclInformation,
    GetTokenInformation, TokenUser, WinBuiltinAdministratorsSid, WinLocalSystemSid,
    ACCESS_ALLOWED_ACE, ACE_HEADER, ACL, ACL_SIZE_INFORMATION, DACL_SECURITY_INFORMATION,
    INHERIT_ONLY_ACE, OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID, SECURITY_ATTRIBUTES,
    SECURITY_MAX_SID_SIZE, TOKEN_QUERY, TOKEN_USER, WELL_KNOWN_SID_TYPE,
};
use windows_sys::Win32::Storage::FileSystem::CreateDirectoryW;
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

use crate::ablage::regel::{Ace, AceArt, Sicherheit, Sid};

/// Speicher, den eine API mit `LocalAlloc` geliefert hat; wird in `Drop` genau einmal freigegeben.
struct Lokal(*mut core::ffi::c_void);

impl Drop for Lokal {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: Der Zeiger stammt aus GetSecurityInfo oder ConvertSidToStringSidW (beide
            // liefern LocalAlloc-Speicher), ist nicht NULL und wird nur hier freigegeben.
            unsafe {
                LocalFree(self.0);
            }
        }
    }
}

/// Handle, das in `Drop` genau einmal geschlossen wird.
struct Handle(HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: Das Handle stammt aus OpenProcessToken, ist gueltig und wird nur hier geschlossen.
        unsafe {
            CloseHandle(self.0);
        }
    }
}

/// SID in einem ausgerichteten Puffer (SID besteht aus u32-Feldern).
struct SidPuffer([u32; SECURITY_MAX_SID_SIZE as usize / 4 + 1]);

impl SidPuffer {
    fn sid(&self) -> PSID {
        self.0.as_ptr() as PSID
    }
}

fn bekannte_sid(art: WELL_KNOWN_SID_TYPE) -> io::Result<SidPuffer> {
    let mut p = SidPuffer([0; SECURITY_MAX_SID_SIZE as usize / 4 + 1]);
    let mut n = SECURITY_MAX_SID_SIZE;
    // SAFETY: p ist ein beschreibbarer, ausgerichteter Puffer von mindestens n Bytes; die
    // Domaenen-SID darf fuer SYSTEM und Administratoren NULL sein. 0 = Fehler, geprueft.
    let ok = unsafe { CreateWellKnownSid(art, null_mut(), p.0.as_mut_ptr().cast(), &mut n) };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(p)
}

/// `TOKEN_USER` des eigenen Prozesses; die SID liegt im selben Puffer.
struct BenutzerSid(Vec<u64>);

impl BenutzerSid {
    fn lesen() -> io::Result<Self> {
        let mut roh: HANDLE = null_mut();
        // SAFETY: GetCurrentProcess liefert ein Pseudo-Handle ohne Schliesspflicht; roh ist eine
        // lokale, beschreibbare Variable. 0 = Fehler, geprueft.
        if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut roh) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let token = Handle(roh);
        let mut n = 0u32;
        // SAFETY: Groessenabfrage: Puffer NULL mit Laenge 0 ist erlaubt, n ist beschreibbar. Der
        // erwartete Fehler (Puffer zu klein) wird ueber n == 0 erkannt.
        unsafe { GetTokenInformation(token.0, TokenUser, null_mut(), 0, &mut n) };
        if n == 0 {
            return Err(io::Error::last_os_error());
        }
        let mut puffer = vec![0u64; (n as usize).div_ceil(8)];
        // SAFETY: puffer ist 8-Byte-ausgerichtet (TOKEN_USER enthaelt einen Zeiger) und hat
        // mindestens n Bytes. 0 = Fehler, geprueft.
        let ok = unsafe {
            GetTokenInformation(token.0, TokenUser, puffer.as_mut_ptr().cast(), n, &mut n)
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Self(puffer))
    }

    fn sid(&self) -> PSID {
        // SAFETY: Der Puffer wurde von GetTokenInformation(TokenUser) gefuellt und beginnt mit
        // TOKEN_USER; dessen SID-Zeiger zeigt in denselben Puffer, der so lange lebt wie self.
        unsafe { (*(self.0.as_ptr() as *const TOKEN_USER)).User.Sid }
    }
}

/// Text einer SID (`S-1-...`) fuer Meldungen.
fn sid_text(sid: PSID) -> String {
    let mut p: *mut u16 = null_mut();
    // SAFETY: sid ist eine gueltige SID (aus der Sicherheitsbeschreibung, die der Aufrufer
    // haelt); p ist beschreibbar. 0 = Fehler.
    if unsafe { ConvertSidToStringSidW(sid, &mut p) } == 0 || p.is_null() {
        return "(SID nicht lesbar)".into();
    }
    let _frei = Lokal(p.cast());
    let mut n = 0usize;
    // SAFETY: p zeigt auf eine nullterminierte UTF-16-Zeichenkette (Vertrag der API), die bis
    // zum Ende dieser Funktion lebt (_frei).
    let text = unsafe {
        while *p.add(n) != 0 {
            n += 1;
        }
        std::slice::from_raw_parts(p, n)
    };
    String::from_utf16_lossy(text)
}

/// Text der SID des eigenen Benutzers.
pub(crate) fn benutzer_sid_text() -> io::Result<String> {
    let b = BenutzerSid::lesen()?;
    Ok(sid_text(b.sid()))
}

/// Legt einen neuen Ordner an, der von Anfang an genau die DACL `sddl` hat.
pub(crate) fn ordner_anlegen(pfad: &std::path::Path, sddl: &str) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    let sddl: Vec<u16> = sddl.encode_utf16().chain([0]).collect();
    let pfad: Vec<u16> = pfad.as_os_str().encode_wide().chain([0]).collect();
    if pfad[..pfad.len() - 1].contains(&0) {
        return Err(io::Error::from(io::ErrorKind::InvalidInput));
    }
    let mut sd: PSECURITY_DESCRIPTOR = null_mut();
    // SAFETY: sddl ist nullterminiert und lebt bis zum Ende der Funktion; sd ist beschreibbar, die Laenge wird nicht
    // verlangt (NULL erlaubt). 0 = Fehler, geprueft.
    let ok = unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            SDDL_REVISION_1,
            &mut sd,
            null_mut(),
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    let sd = Lokal(sd);
    let sa = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: sd.0,
        bInheritHandle: 0,
    };
    // SAFETY: pfad ist nullterminiert, sa und die Sicherheitsbeschreibung darin leben waehrend des Aufrufs. 0 = Fehler,
    // geprueft.
    if unsafe { CreateDirectoryW(pfad.as_ptr(), &sa) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Besitzer und DACL des geoeffneten Objekts (R-2 a), die SIDs eingeordnet gegen den eigenen
/// Benutzer, SYSTEM und Administratoren. Das Objekt muss mit `READ_CONTROL` geoeffnet sein.
pub(crate) fn sicherheit(objekt: &File) -> io::Result<Sicherheit> {
    let benutzer = BenutzerSid::lesen()?;
    let system = bekannte_sid(WinLocalSystemSid)?;
    let admins = bekannte_sid(WinBuiltinAdministratorsSid)?;
    let einordnen = |sid: PSID| -> Sid {
        // SAFETY: Alle vier SIDs sind gueltig und leben waehrend des Vergleichs (sid in der
        // Sicherheitsbeschreibung, die anderen in lokalen Puffern).
        let gleich = |b: PSID| unsafe { EqualSid(sid, b) } != 0;
        if gleich(benutzer.sid()) {
            Sid::Benutzer
        } else if gleich(system.sid()) {
            Sid::System
        } else if gleich(admins.sid()) {
            Sid::Administratoren
        } else {
            Sid::Andere(sid_text(sid))
        }
    };
    let mut besitzer: PSID = null_mut();
    let mut dacl: *mut ACL = null_mut();
    let mut sd: PSECURITY_DESCRIPTOR = null_mut();
    // SAFETY: Der Handle gehoert `objekt` und bleibt waehrend des Aufrufs gueltig; alle
    // Ausgabezeiger sind lokale, beschreibbare Variablen; Gruppe und SACL werden nicht verlangt
    // (NULL erlaubt). Besitzer und DACL zeigen danach in sd.
    let r = unsafe {
        GetSecurityInfo(
            objekt.as_raw_handle() as HANDLE,
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
            &mut besitzer,
            null_mut(),
            &mut dacl,
            null_mut(),
            &mut sd,
        )
    };
    if r != ERROR_SUCCESS {
        return Err(io::Error::from_raw_os_error(r as i32));
    }
    let _sd = Lokal(sd);
    if besitzer.is_null() {
        return Err(io::Error::other("kein Besitzer gemeldet"));
    }
    let besitzer = einordnen(besitzer);
    if dacl.is_null() {
        return Ok(Sicherheit {
            besitzer,
            dacl: None,
        });
    }
    // SAFETY: Die Struktur besteht nur aus Ganzzahlen; Null ist ein gueltiger Anfangswert.
    let mut info: ACL_SIZE_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: dacl zeigt in sd (lebt bis zum Ende der Funktion); Zeiger und Laenge beschreiben
    // genau die lokale Struktur info. 0 = Fehler, geprueft.
    let ok = unsafe {
        GetAclInformation(
            dacl,
            (&mut info as *mut ACL_SIZE_INFORMATION).cast(),
            std::mem::size_of::<ACL_SIZE_INFORMATION>() as u32,
            AclSizeInformation,
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    let mut aces = Vec::with_capacity(info.AceCount as usize);
    for i in 0..info.AceCount {
        let mut p: *mut core::ffi::c_void = null_mut();
        // SAFETY: dacl ist gueltig, i < AceCount; p ist beschreibbar. 0 = Fehler, geprueft.
        if unsafe { GetAce(dacl, i, &mut p) } == 0 || p.is_null() {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: p zeigt auf einen ACE im Speicher von sd; jeder ACE beginnt mit ACE_HEADER.
        let kopf = unsafe { &*(p as *const ACE_HEADER) };
        // Arten nach winnt.h: 0 erlaubt, 1 verweigert, 9 erlaubt mit Callback, 10 verweigert mit
        // Callback (alle mit dem Aufbau von ACCESS_ALLOWED_ACE).
        let art = match kopf.AceType {
            0 | 9 => AceArt::Erlauben,
            1 | 10 => AceArt::Verweigern,
            t => AceArt::Unbekannt(t),
        };
        let nur_vererbt = u32::from(kopf.AceFlags) & INHERIT_ONLY_ACE != 0;
        let (maske, sid) = match art {
            AceArt::Unbekannt(_) => (0, Sid::Andere(String::new())),
            _ => {
                // SAFETY: Fuer die Arten 0, 1, 9 und 10 hat der ACE den Aufbau
                // ACCESS_ALLOWED_ACE (Kopf, Maske, SID ab SidStart) und liegt vollstaendig in sd.
                let a = unsafe { &*(p as *const ACCESS_ALLOWED_ACE) };
                (a.Mask, einordnen(std::ptr::addr_of!(a.SidStart) as PSID))
            }
        };
        aces.push(Ace {
            art,
            nur_vererbt,
            maske,
            sid,
        });
    }
    Ok(Sicherheit {
        besitzer,
        dacl: Some(aces),
    })
}
