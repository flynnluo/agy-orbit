//! Minimal safe wrapper over system `libsqlite3` (zero extra crates).

use std::error::Error;
use std::ffi::{c_char, c_double, c_int, c_void, CStr, CString};
use std::fmt;
use std::ptr;
use std::slice;

const SQLITE_OK: c_int = 0;
const SQLITE_BUSY: c_int = 5;
const SQLITE_LOCKED: c_int = 6;
const SQLITE_ROW: c_int = 100;
const SQLITE_DONE: c_int = 101;

const SQLITE_NULL: c_int = 5;

const SQLITE_OPEN_READONLY: c_int = 0x0000_0001;
const SQLITE_OPEN_READWRITE: c_int = 0x0000_0002;
const SQLITE_OPEN_CREATE: c_int = 0x0000_0004;
const SQLITE_OPEN_NOMUTEX: c_int = 0x0000_8000;

fn sqlite_transient() -> Option<unsafe extern "C" fn(*mut c_void)> {
    // SQLITE_TRANSIENT is defined as ((sqlite3_destructor_type)-1).
    unsafe { std::mem::transmute::<isize, Option<unsafe extern "C" fn(*mut c_void)>>(-1) }
}

#[repr(C)]
struct Sqlite3 {
    _private: [u8; 0],
}

#[repr(C)]
struct Sqlite3Stmt {
    _private: [u8; 0],
}

#[link(name = "sqlite3")]
extern "C" {
    fn sqlite3_open_v2(
        filename: *const c_char,
        pp_db: *mut *mut Sqlite3,
        flags: c_int,
        z_vfs: *const c_char,
    ) -> c_int;
    fn sqlite3_close_v2(db: *mut Sqlite3) -> c_int;
    fn sqlite3_exec(
        db: *mut Sqlite3,
        sql: *const c_char,
        callback: Option<unsafe extern "C" fn(*mut c_void, c_int, *mut *mut c_char, *mut *mut c_char) -> c_int>,
        arg: *mut c_void,
        errmsg: *mut *mut c_char,
    ) -> c_int;
    fn sqlite3_prepare_v2(
        db: *mut Sqlite3,
        z_sql: *const c_char,
        n_byte: c_int,
        pp_stmt: *mut *mut Sqlite3Stmt,
        pz_tail: *mut *const c_char,
    ) -> c_int;
    fn sqlite3_step(stmt: *mut Sqlite3Stmt) -> c_int;
    fn sqlite3_reset(stmt: *mut Sqlite3Stmt) -> c_int;
    fn sqlite3_clear_bindings(stmt: *mut Sqlite3Stmt) -> c_int;
    fn sqlite3_finalize(stmt: *mut Sqlite3Stmt) -> c_int;
    fn sqlite3_bind_null(stmt: *mut Sqlite3Stmt, idx: c_int) -> c_int;
    fn sqlite3_bind_int64(stmt: *mut Sqlite3Stmt, idx: c_int, val: i64) -> c_int;
    fn sqlite3_bind_double(stmt: *mut Sqlite3Stmt, idx: c_int, val: c_double) -> c_int;
    fn sqlite3_bind_text(
        stmt: *mut Sqlite3Stmt,
        idx: c_int,
        val: *const c_char,
        len: c_int,
        destructor: Option<unsafe extern "C" fn(*mut c_void)>,
    ) -> c_int;
    fn sqlite3_bind_blob(
        stmt: *mut Sqlite3Stmt,
        idx: c_int,
        val: *const c_void,
        len: c_int,
        destructor: Option<unsafe extern "C" fn(*mut c_void)>,
    ) -> c_int;
    fn sqlite3_column_type(stmt: *mut Sqlite3Stmt, col: c_int) -> c_int;
    fn sqlite3_column_int64(stmt: *mut Sqlite3Stmt, col: c_int) -> i64;
    fn sqlite3_column_text(stmt: *mut Sqlite3Stmt, col: c_int) -> *const u8;
    fn sqlite3_column_blob(stmt: *mut Sqlite3Stmt, col: c_int) -> *const c_void;
    fn sqlite3_column_bytes(stmt: *mut Sqlite3Stmt, col: c_int) -> c_int;
    fn sqlite3_changes(db: *mut Sqlite3) -> c_int;
    fn sqlite3_errcode(db: *mut Sqlite3) -> c_int;
    fn sqlite3_errmsg(db: *mut Sqlite3) -> *const c_char;
    fn sqlite3_free(ptr: *mut c_void);
}

#[derive(Debug, Clone)]
pub struct SqliteError {
    pub code: i32,
    pub message: String,
}

impl SqliteError {
    pub fn is_busy(&self) -> bool {
        self.code == SQLITE_BUSY
            || self.code == SQLITE_LOCKED
            || self.message.contains("SQLITE_BUSY")
            || self.message.contains("database is locked")
    }
}

impl fmt::Display for SqliteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "sqlite error ({}): {}", self.code, self.message)
    }
}

impl Error for SqliteError {}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub enum SqlVal {
    Null,
    Int(i64),
    Real(f64),
    Text(String),
    Blob(Vec<u8>),
}

impl From<i64> for SqlVal {
    fn from(v: i64) -> Self {
        Self::Int(v)
    }
}

impl From<i32> for SqlVal {
    fn from(v: i32) -> Self {
        Self::Int(v as i64)
    }
}

impl From<u64> for SqlVal {
    fn from(v: u64) -> Self {
        Self::Int(v as i64)
    }
}

impl From<usize> for SqlVal {
    fn from(v: usize) -> Self {
        Self::Int(v as i64)
    }
}

impl From<f64> for SqlVal {
    fn from(v: f64) -> Self {
        Self::Real(v)
    }
}

impl From<&str> for SqlVal {
    fn from(v: &str) -> Self {
        Self::Text(v.to_owned())
    }
}

impl From<String> for SqlVal {
    fn from(v: String) -> Self {
        Self::Text(v)
    }
}

impl<T: Into<SqlVal>> From<Option<T>> for SqlVal {
    fn from(v: Option<T>) -> Self {
        match v {
            Some(inner) => inner.into(),
            None => Self::Null,
        }
    }
}

pub struct Connection {
    raw: *mut Sqlite3,
}

// SQLite connection opened with NOMUTEX is safe to move across threads when guarded by a Mutex.
unsafe impl Send for Connection {}

impl Connection {
    fn open_with_flags(path: &str, flags: c_int) -> Result<Self, SqliteError> {
        let c_path = CString::new(path).map_err(|_| SqliteError {
            code: -1,
            message: "database path contains NUL byte".to_owned(),
        })?;
        let mut raw: *mut Sqlite3 = ptr::null_mut();
        let rc = unsafe { sqlite3_open_v2(c_path.as_ptr(), &mut raw, flags, ptr::null()) };
        if rc != SQLITE_OK {
            let msg = if !raw.is_null() {
                let s = unsafe { CStr::from_ptr(sqlite3_errmsg(raw)) }
                    .to_string_lossy()
                    .into_owned();
                unsafe { sqlite3_close_v2(raw) };
                s
            } else {
                format!("sqlite3_open_v2 failed for {path}")
            };
            return Err(SqliteError { code: rc, message: msg });
        }
        Ok(Self { raw })
    }

    pub fn open(path: &str) -> Result<Self, SqliteError> {
        Self::open_with_flags(
            path,
            SQLITE_OPEN_READWRITE | SQLITE_OPEN_CREATE | SQLITE_OPEN_NOMUTEX,
        )
    }

    pub fn open_read_only(path: &str) -> Result<Self, SqliteError> {
        Self::open_with_flags(path, SQLITE_OPEN_READONLY | SQLITE_OPEN_NOMUTEX)
    }

    fn last_error(&self, fallback_code: c_int) -> SqliteError {
        let code = unsafe { sqlite3_errcode(self.raw) };
        let msg = unsafe { CStr::from_ptr(sqlite3_errmsg(self.raw)) }
            .to_string_lossy()
            .into_owned();
        SqliteError {
            code: if code != 0 { code } else { fallback_code },
            message: msg,
        }
    }

    pub fn exec(&self, sql: &str) -> Result<(), SqliteError> {
        let c_sql = CString::new(sql).map_err(|_| SqliteError {
            code: -1,
            message: "SQL contains NUL byte".to_owned(),
        })?;
        let mut errmsg: *mut c_char = ptr::null_mut();
        let rc = unsafe { sqlite3_exec(self.raw, c_sql.as_ptr(), None, ptr::null_mut(), &mut errmsg) };
        if rc != SQLITE_OK {
            let msg = if !errmsg.is_null() {
                let s = unsafe { CStr::from_ptr(errmsg) }.to_string_lossy().into_owned();
                unsafe { sqlite3_free(errmsg as *mut c_void) };
                s
            } else {
                self.last_error(rc).message
            };
            return Err(SqliteError { code: rc, message: msg });
        }
        Ok(())
    }

    pub fn prepare(&self, sql: &str) -> Result<Statement<'_>, SqliteError> {
        let mut stmt: *mut Sqlite3Stmt = ptr::null_mut();
        let bytes = sql.as_bytes();
        let rc = unsafe {
            sqlite3_prepare_v2(
                self.raw,
                bytes.as_ptr() as *const c_char,
                bytes.len() as c_int,
                &mut stmt,
                ptr::null_mut(),
            )
        };
        if rc != SQLITE_OK {
            return Err(self.last_error(rc));
        }
        Ok(Statement { conn: self, raw: stmt })
    }

    pub fn execute(&self, sql: &str, params: &[SqlVal]) -> Result<usize, SqliteError> {
        let mut stmt = self.prepare(sql)?;
        stmt.bind_all(params)?;
        let _ = stmt.step()?;
        Ok(self.changes())
    }

    pub fn changes(&self) -> usize {
        let c = unsafe { sqlite3_changes(self.raw) };
        c.max(0) as usize
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        if !self.raw.is_null() {
            unsafe { sqlite3_close_v2(self.raw) };
            self.raw = ptr::null_mut();
        }
    }
}

pub struct Statement<'conn> {
    conn: &'conn Connection,
    raw: *mut Sqlite3Stmt,
}

impl<'conn> Statement<'conn> {
    pub fn bind_all(&mut self, params: &[SqlVal]) -> Result<(), SqliteError> {
        unsafe {
            sqlite3_reset(self.raw);
            sqlite3_clear_bindings(self.raw);
        }
        for (idx, val) in params.iter().enumerate() {
            let pos = (idx + 1) as c_int;
            let rc = match val {
                SqlVal::Null => unsafe { sqlite3_bind_null(self.raw, pos) },
                SqlVal::Int(n) => unsafe { sqlite3_bind_int64(self.raw, pos, *n) },
                SqlVal::Real(f) => unsafe { sqlite3_bind_double(self.raw, pos, *f) },
                SqlVal::Text(s) => unsafe {
                    sqlite3_bind_text(
                        self.raw,
                        pos,
                        s.as_ptr() as *const c_char,
                        s.len() as c_int,
                        sqlite_transient(),
                    )
                },
                SqlVal::Blob(b) => unsafe {
                    sqlite3_bind_blob(
                        self.raw,
                        pos,
                        b.as_ptr() as *const c_void,
                        b.len() as c_int,
                        sqlite_transient(),
                    )
                },
            };
            if rc != SQLITE_OK {
                return Err(self.conn.last_error(rc));
            }
        }
        Ok(())
    }

    pub fn step(&mut self) -> Result<bool, SqliteError> {
        let rc = unsafe { sqlite3_step(self.raw) };
        match rc {
            SQLITE_ROW => Ok(true),
            SQLITE_DONE => Ok(false),
            _ => Err(self.conn.last_error(rc)),
        }
    }

    pub fn query_map<T, F>(&mut self, params: &[SqlVal], mut f: F) -> Result<Vec<T>, SqliteError>
    where
        F: FnMut(&Statement<'conn>) -> T,
    {
        self.bind_all(params)?;
        let mut out = Vec::new();
        while self.step()? {
            out.push(f(self));
        }
        Ok(out)
    }

    pub fn query_row_opt<T, F>(&mut self, params: &[SqlVal], f: F) -> Result<Option<T>, SqliteError>
    where
        F: FnOnce(&Statement<'conn>) -> T,
    {
        self.bind_all(params)?;
        if self.step()? {
            Ok(Some(f(self)))
        } else {
            Ok(None)
        }
    }

    pub fn is_null(&self, col: i32) -> bool {
        unsafe { sqlite3_column_type(self.raw, col) == SQLITE_NULL }
    }

    pub fn column_i64(&self, col: i32) -> i64 {
        unsafe { sqlite3_column_int64(self.raw, col) }
    }

    pub fn column_opt_i64(&self, col: i32) -> Option<i64> {
        if self.is_null(col) {
            None
        } else {
            Some(self.column_i64(col))
        }
    }

    pub fn column_string(&self, col: i32) -> String {
        self.column_opt_string(col).unwrap_or_default()
    }

    pub fn column_opt_string(&self, col: i32) -> Option<String> {
        if self.is_null(col) {
            return None;
        }
        let ptr = unsafe { sqlite3_column_text(self.raw, col) };
        let len = unsafe { sqlite3_column_bytes(self.raw, col) };
        if ptr.is_null() || len <= 0 {
            return Some(String::new());
        }
        let bytes = unsafe { slice::from_raw_parts(ptr, len as usize) };
        Some(String::from_utf8_lossy(bytes).into_owned())
    }

    pub fn column_blob(&self, col: i32) -> Vec<u8> {
        if self.is_null(col) {
            return Vec::new();
        }
        let ptr = unsafe { sqlite3_column_blob(self.raw, col) };
        let len = unsafe { sqlite3_column_bytes(self.raw, col) };
        if ptr.is_null() || len <= 0 {
            return Vec::new();
        }
        let bytes = unsafe { slice::from_raw_parts(ptr as *const u8, len as usize) };
        bytes.to_vec()
    }
}

impl Drop for Statement<'_> {
    fn drop(&mut self) {
        if !self.raw.is_null() {
            unsafe { sqlite3_finalize(self.raw) };
            self.raw = ptr::null_mut();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use orbit_agy::time::now_nanos;
    use std::fs;

    #[test]
    fn memory_crud_blobs_nulls_and_changes() {
        let conn = Connection::open(":memory:").unwrap();
        conn.exec("CREATE TABLE t (id INTEGER PRIMARY KEY, name TEXT, note TEXT, raw BLOB);").unwrap();
        let ch = conn
            .execute(
                "INSERT INTO t (id, name, note, raw) VALUES (?, ?, ?, ?)",
                &[
                    SqlVal::Int(1),
                    SqlVal::Text("hello".to_owned()),
                    SqlVal::Null,
                    SqlVal::Blob(vec![0x01, 0x02, 0xff]),
                ],
            )
            .unwrap();
        assert_eq!(ch, 1);

        let mut stmt = conn.prepare("SELECT id, name, note, raw FROM t WHERE id = ?").unwrap();
        let row = stmt
            .query_row_opt(&[SqlVal::Int(1)], |s| {
                (s.column_i64(0), s.column_string(1), s.column_opt_string(2), s.column_blob(3))
            })
            .unwrap()
            .unwrap();
        assert_eq!(row.0, 1);
        assert_eq!(row.1, "hello");
        assert_eq!(row.2, None);
        assert_eq!(row.3, vec![0x01, 0x02, 0xff]);
    }

    #[test]
    fn read_only_open_blocks_writes() {
        let path = std::env::temp_dir().join(format!("pulse-ro-{}-{}.db", std::process::id(), now_nanos()));
        let path_s = path.to_string_lossy().into_owned();
        {
            let rw = Connection::open(&path_s).unwrap();
            rw.exec("CREATE TABLE items (v INT); INSERT INTO items VALUES (42);").unwrap();
        }
        let ro = Connection::open_read_only(&path_s).unwrap();
        let mut st = ro.prepare("SELECT v FROM items").unwrap();
        let vals = st.query_map(&[], |s| s.column_i64(0)).unwrap();
        assert_eq!(vals, vec![42]);
        assert!(ro.exec("INSERT INTO items VALUES (7);").is_err());
        drop(st);
        drop(ro);
        let _ = fs::remove_file(&path);
    }
}
