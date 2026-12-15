//! ODBC 3.8 diagnostic record stack (`SQLGetDiagRecW`, `SQLGetDiagFieldW`).

use crate::odbc_types::*;

#[derive(Debug, Clone)]
pub struct DiagRec {
    pub sqlstate: [u8; 5],
    pub native_error: SQLINTEGER,
    pub message: String,
}

impl DiagRec {
    pub fn new(sqlstate: &str, native_error: SQLINTEGER, message: impl Into<String>) -> Self {
        let mut state = *b"HY000";
        let bytes = sqlstate.as_bytes();
        let n = bytes.len().min(5);
        state[..n].copy_from_slice(&bytes[..n]);
        Self {
            sqlstate: state,
            native_error,
            message: format!("[AthenaODBC] {}", message.into()),
        }
    }

    pub fn sqlstate_str(&self) -> &str {
        std::str::from_utf8(&self.sqlstate).unwrap_or("HY000")
    }
}

#[derive(Debug, Default, Clone)]
pub struct DiagList {
    pub records: Vec<DiagRec>,
}

impl DiagList {
    pub fn clear(&mut self) {
        self.records.clear();
    }

    pub fn push(&mut self, sqlstate: &str, message: impl Into<String>) {
        self.records.push(DiagRec::new(sqlstate, 0, message));
    }

    pub fn push_native(&mut self, sqlstate: &str, native: SQLINTEGER, message: impl Into<String>) {
        self.records.push(DiagRec::new(sqlstate, native, message));
    }

    pub fn get(&self, rec_number: SQLSMALLINT) -> Option<&DiagRec> {
        if rec_number < 1 {
            return None;
        }
        self.records.get((rec_number - 1) as usize)
    }

    pub fn len(&self) -> usize {
        self.records.len()
    }
}
