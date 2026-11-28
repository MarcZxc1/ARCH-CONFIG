use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_int, c_void};
use std::path::Path;

pub const SQLITE_OK: c_int = 0;
pub const SQLITE_ROW: c_int = 100;
pub const SQLITE_DONE: c_int = 101;
pub const SQLITE_OPEN_READONLY: c_int = 0x0000_0001;

#[link(name = "sqlite3")]
extern "C" {
    pub fn sqlite3_open_v2(
        filename: *const c_char,
        pp_db: *mut *mut c_void,
        flags: c_int,
        z_vfs: *const c_char,
    ) -> c_int;
    pub fn sqlite3_close(db: *mut c_void) -> c_int;
    pub fn sqlite3_busy_timeout(db: *mut c_void, ms: c_int) -> c_int;
    pub fn sqlite3_prepare_v2(
        db: *mut c_void,
        z_sql: *const c_char,
        n_byte: c_int,
        pp_stmt: *mut *mut c_void,
        pz_tail: *mut *const c_char,
    ) -> c_int;
    pub fn sqlite3_step(stmt: *mut c_void) -> c_int;
    pub fn sqlite3_column_int(stmt: *mut c_void, col: c_int) -> c_int;
    pub fn sqlite3_column_int64(stmt: *mut c_void, col: c_int) -> i64;
    pub fn sqlite3_column_double(stmt: *mut c_void, col: c_int) -> f64;
    pub fn sqlite3_column_text(stmt: *mut c_void, col: c_int) -> *const c_char;
    pub fn sqlite3_finalize(stmt: *mut c_void) -> c_int;
    pub fn sqlite3_errmsg(db: *mut c_void) -> *const c_char;
}

/// Safe read-only handle over system `libsqlite3`.
pub struct SqliteDb(*mut c_void);

impl Drop for SqliteDb {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                sqlite3_close(self.0);
            }
        }
    }
}

/// Safe prepared statement handle that finalizes on drop.
pub struct SqliteStmt(*mut c_void);

impl Drop for SqliteStmt {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                sqlite3_finalize(self.0);
            }
        }
    }
}

impl SqliteDb {
    /// Open an existing SQLite database in read-only mode with a 10s busy timeout.
    pub fn open_readonly(path: &Path) -> Result<Self, String> {
        let c_path = CString::new(path.to_string_lossy().as_bytes())
            .map_err(|_| "invalid sqlite path".to_string())?;
        let mut db: *mut c_void = std::ptr::null_mut();
        let rc = unsafe {
            sqlite3_open_v2(c_path.as_ptr(), &mut db, SQLITE_OPEN_READONLY, std::ptr::null())
        };
        if rc != SQLITE_OK || db.is_null() {
            let msg = if db.is_null() {
                format!("sqlite3_open_v2 failed ({rc})")
            } else {
                let err = unsafe { CStr::from_ptr(sqlite3_errmsg(db)) }
                    .to_string_lossy()
                    .into_owned();
                unsafe { sqlite3_close(db) };
                err
            };
            return Err(msg);
        }
        unsafe { sqlite3_busy_timeout(db, 10_000) };
        Ok(Self(db))
    }

    pub fn prepare(&self, sql: &str) -> Result<SqliteStmt, String> {
        let c_sql = CString::new(sql).map_err(|_| "interior NUL in SQL".to_string())?;
        let mut stmt: *mut c_void = std::ptr::null_mut();
        let rc = unsafe {
            sqlite3_prepare_v2(self.0, c_sql.as_ptr(), -1, &mut stmt, std::ptr::null_mut())
        };
        if rc != SQLITE_OK || stmt.is_null() {
            return Err(self.last_error());
        }
        Ok(SqliteStmt(stmt))
    }

    pub fn last_error(&self) -> String {
        unsafe { CStr::from_ptr(sqlite3_errmsg(self.0)) }
            .to_string_lossy()
            .into_owned()
    }
}

impl SqliteStmt {
    pub fn step(&self) -> c_int {
        unsafe { sqlite3_step(self.0) }
    }

    pub fn col_int(&self, col: c_int) -> i32 {
        unsafe { sqlite3_column_int(self.0, col) }
    }

    pub fn col_i64(&self, col: c_int) -> i64 {
        unsafe { sqlite3_column_int64(self.0, col) }
    }

    pub fn col_f64(&self, col: c_int) -> f64 {
        unsafe { sqlite3_column_double(self.0, col) }
    }

    pub fn col_text(&self, col: c_int) -> Option<String> {
        let ptr = unsafe { sqlite3_column_text(self.0, col) };
        if ptr.is_null() {
            None
        } else {
            Some(unsafe { CStr::from_ptr(ptr) }.to_string_lossy().into_owned())
        }
    }
}
