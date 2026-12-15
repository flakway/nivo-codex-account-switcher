//! Use the SQLite shipped with Windows; never load a DLL from the profile.
use crate::account::{Result, err};
use libloading::Library;
use std::{
    ffi::{CString, c_char, c_int, c_void},
    path::Path,
    ptr,
};

type Open = unsafe extern "C" fn(*const c_char, *mut *mut c_void, c_int, *const c_char) -> c_int;
type Close = unsafe extern "C" fn(*mut c_void) -> c_int;
type Exec = unsafe extern "C" fn(
    *mut c_void,
    *const c_char,
    *const c_void,
    *mut c_void,
    *mut *mut c_char,
) -> c_int;
type Free = unsafe extern "C" fn(*mut c_void);
type Prepare = unsafe extern "C" fn(
    *mut c_void,
    *const c_char,
    c_int,
    *mut *mut c_void,
    *const c_void,
) -> c_int;
type Step = unsafe extern "C" fn(*mut c_void) -> c_int;
type Column = unsafe extern "C" fn(*mut c_void, c_int) -> i64;
type Finalize = unsafe extern "C" fn(*mut c_void) -> c_int;

pub struct Cookies {
    db: *mut c_void,
    close: Close,
    exec: Exec,
    free: Free,
    prepare: Prepare,
    step: Step,
    column: Column,
    finalize: Finalize,
    _library: Library,
}
impl Cookies {
    pub fn open(path: &Path) -> Result<Self> {
        Self::open_flags(path, 2)
    }
    #[cfg(test)]
    pub fn fixture(path: &Path) -> Result<Self> {
        Self::open_flags(path, 6)
    }
    fn open_flags(path: &Path, flags: i32) -> Result<Self> {
        let system = std::env::var_os("SystemRoot").ok_or("Missing Windows directory")?;
        // All function pointers have SQLite's C ABI and stay within the library lifetime.
        unsafe {
            let library =
                Library::new(Path::new(&system).join("System32/winsqlite3.dll")).map_err(err)?;
            let open: Open = *library.get(b"sqlite3_open_v2\0").map_err(err)?;
            let mut s = Self {
                db: ptr::null_mut(),
                close: *library.get(b"sqlite3_close\0").map_err(err)?,
                exec: *library.get(b"sqlite3_exec\0").map_err(err)?,
                free: *library.get(b"sqlite3_free\0").map_err(err)?,
                prepare: *library.get(b"sqlite3_prepare_v2\0").map_err(err)?,
                step: *library.get(b"sqlite3_step\0").map_err(err)?,
                column: *library.get(b"sqlite3_column_int64\0").map_err(err)?,
                finalize: *library.get(b"sqlite3_finalize\0").map_err(err)?,
                _library: library,
            };
            let name = CString::new(path.to_string_lossy().as_bytes()).map_err(err)?;
            // READWRITE, without CREATE: a wrong path must not create an empty store.
            if open(name.as_ptr(), &mut s.db, flags, ptr::null()) != 0 {
                return Err(format!("Cannot open cookies: {}", path.display()));
            }
            s.exec("BEGIN IMMEDIATE")?;
            s.count("SELECT count(*) FROM sqlite_master")?;
            Ok(s)
        }
    }
    pub fn exec(&self, sql: &str) -> Result<()> {
        let sql = CString::new(sql).map_err(err)?;
        let mut detail = ptr::null_mut();
        unsafe {
            let code = (self.exec)(
                self.db,
                sql.as_ptr(),
                ptr::null(),
                ptr::null_mut(),
                &mut detail,
            );
            let message = if detail.is_null() {
                String::new()
            } else {
                let message = std::ffi::CStr::from_ptr(detail)
                    .to_string_lossy()
                    .into_owned();
                (self.free)(detail.cast());
                message
            };
            if code != 0 {
                return Err(format!("Cookie database ({code}): {message}"));
            }
        }
        Ok(())
    }
    pub fn count(&self, sql: &str) -> Result<i64> {
        let sql = CString::new(sql).map_err(err)?;
        let mut statement = ptr::null_mut();
        unsafe {
            let code = (self.prepare)(self.db, sql.as_ptr(), -1, &mut statement, ptr::null());
            if code != 0 {
                if !statement.is_null() {
                    (self.finalize)(statement);
                }
                return Err(format!("Cannot query cookie database ({code})"));
            }
            let result = if (self.step)(statement) == 100 {
                Ok((self.column)(statement, 0))
            } else {
                Err("Cannot read cookie database".into())
            };
            (self.finalize)(statement);
            result
        }
    }
    pub fn reset(&self) -> Result<()> {
        if self.count("SELECT count(*) FROM sqlite_master WHERE type='table' AND name='cookies'")?
            > 0
        {
            let predicate = super::device_reset::DOMAINS.iter().map(|domain| {
                format!("lower(host_key) IN ('{domain}', '.{domain}') OR lower(host_key) LIKE '%.{domain}'")
            }).collect::<Vec<_>>().join(" OR ");
            let others = format!("SELECT count(*) FROM cookies WHERE NOT ({predicate})");
            let count = self.count(&others)?;
            self.exec(&format!("DELETE FROM cookies WHERE {predicate}"))?;
            if self.count(&format!("SELECT count(*) FROM cookies WHERE {predicate}"))? != 0
                || self.count(&others)? != count
            {
                return Err("Cookie reset verification failed".into());
            }
        }
        self.exec("COMMIT")
    }
}
impl Drop for Cookies {
    fn drop(&mut self) {
        if !self.db.is_null() {
            unsafe {
                (self.close)(self.db);
            }
        }
    }
}
