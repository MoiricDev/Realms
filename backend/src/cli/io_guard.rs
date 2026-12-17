#![forbid(unsafe_code)]
//! Carbon High hardened bounded I/O and flag-smuggling validation for the `realms` CLI.

use serde_json::{Value, json};
use std::{
    fs::File,
    io::{self, Read},
    path::Path,
};

pub const MAX_INPUT_BYTES: usize = 16 * 1024 * 1024;
const CHUNK_SIZE: usize = 64 * 1024;

#[derive(Debug, Clone)]
pub struct CliError {
    pub exit_code: i32,
    pub code: &'static str,
    pub message: String,
}

impl CliError {
    fn new(exit_code: i32, code: &'static str, msg: impl Into<String>) -> Self {
        Self {
            exit_code,
            code,
            message: msg.into(),
        }
    }
    pub fn io(code: &'static str, msg: impl Into<String>) -> Self {
        Self::new(1, code, msg)
    }
    pub fn invalid(code: &'static str, msg: impl Into<String>) -> Self {
        Self::new(2, code, msg)
    }
    pub fn too_large(msg: impl Into<String>) -> Self {
        Self::new(3, "input_too_large", msg)
    }
    pub fn to_json_envelope(&self) -> Value {
        json!({"ok": false, "error_code": self.code, "error": self.message})
    }
}

/// Reject flag smuggling like `--input=--smuggled` or `--out=--foo`.
pub fn validate_path_arg(flag: &str, value: &str) -> Result<(), CliError> {
    if value.is_empty() || (value != "-" && value.starts_with('-')) {
        return Err(CliError::invalid(
            "invalid_argument",
            format!("invalid value for {flag}: '{value}'"),
        ));
    }
    Ok(())
}

/// Read at most `MAX_INPUT_BYTES` (16 MiB) from stdin (`"-"`) or a regular file.
/// Rejects Unix FIFOs, sockets, and devices pre-open (`exit 1`) and oversized inputs (`exit 3`).
pub fn read_bounded_input(spec: &str) -> Result<Vec<u8>, CliError> {
    validate_path_arg("--input", spec)?;
    if spec == "-" {
        return read_capped(io::stdin().lock());
    }
    let path = Path::new(spec);
    let meta = std::fs::metadata(path)
        .map_err(|e| CliError::io("io_error", format!("cannot stat '{}': {e}", path.display())))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::FileTypeExt;
        let ft = meta.file_type();
        if ft.is_fifo() || ft.is_socket() || ft.is_char_device() || ft.is_block_device() {
            return Err(CliError::io(
                "unsupported_file_type",
                format!("refusing special file '{}'", path.display()),
            ));
        }
    }
    if !meta.is_file() {
        return Err(CliError::io(
            "unsupported_file_type",
            format!("'{}' is not a regular file", path.display()),
        ));
    }
    if meta.len() > MAX_INPUT_BYTES as u64 {
        return Err(CliError::too_large(format!(
            "input exceeds {MAX_INPUT_BYTES} byte limit ({} bytes)",
            meta.len()
        )));
    }
    let file = File::open(path)
        .map_err(|e| CliError::io("io_error", format!("cannot open '{}': {e}", path.display())))?;
    read_capped(file)
}

fn read_capped<R: Read>(reader: R) -> Result<Vec<u8>, CliError> {
    let mut limited = reader.take((MAX_INPUT_BYTES as u64) + 1);
    let mut buf = Vec::with_capacity(CHUNK_SIZE);
    let mut chunk = [0u8; CHUNK_SIZE];
    loop {
        let n = limited
            .read(&mut chunk)
            .map_err(|e| CliError::io("io_error", format!("read error: {e}")))?;
        if n == 0 {
            return Ok(buf);
        }
        if buf.len().saturating_add(n) > MAX_INPUT_BYTES {
            return Err(CliError::too_large(format!(
                "input stream exceeded {MAX_INPUT_BYTES} byte limit"
            )));
        }
        buf.extend_from_slice(&chunk[..n]);
    }
}
