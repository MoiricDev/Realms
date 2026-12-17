#![forbid(unsafe_code)]
//! Strict JSON lexer/validator for the `realms` CLI (rejects `null`, duplicate keys,
//! `-0`, `-1e-60`, `1e39`, `> u64::MAX`, and unknown object keys).

pub use crate::cli::io_guard::{CliError, read_bounded_input, validate_path_arg};
use serde_json::Value;
use std::collections::HashSet;

/// Reject any unknown keys in a JSON object against an exact allowlist.
pub fn reject_unknown_keys(obj: &Value, allowed: &[&str]) -> Result<(), CliError> {
    let map = obj
        .as_object()
        .ok_or_else(|| CliError::invalid("invalid_json", "expected JSON object"))?;
    for key in map.keys() {
        if !allowed.contains(&key.as_str()) {
            return Err(CliError::invalid(
                "unknown_key",
                format!("unknown JSON key '{key}'"),
            ));
        }
    }
    Ok(())
}

/// Strictly validate JSON before parsing into `serde_json::Value` with lossless `u64` preservation.
pub fn parse_strict_json(bytes: &[u8]) -> Result<Value, CliError> {
    let text = std::str::from_utf8(bytes)
        .map_err(|e| CliError::invalid("invalid_utf8", format!("input is not UTF-8: {e}")))?;
    let mut validator = StrictValidator {
        bytes: text.as_bytes(),
        pos: 0,
    };
    validator.skip_ws();
    validator.parse_value(0)?;
    validator.skip_ws();
    if validator.pos != validator.bytes.len() {
        return Err(CliError::invalid(
            "invalid_json",
            "trailing non-whitespace characters after JSON value",
        ));
    }
    serde_json::from_str(text)
        .map_err(|e| CliError::invalid("invalid_json", format!("JSON parse error: {e}")))
}

struct StrictValidator<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> StrictValidator<'a> {
    fn skip_ws(&mut self) {
        while self.pos < self.bytes.len()
            && matches!(self.bytes[self.pos], b' ' | b'\t' | b'\r' | b'\n')
        {
            self.pos += 1;
        }
    }
    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }
    fn parse_value(&mut self, depth: usize) -> Result<(), CliError> {
        if depth > 64 {
            return Err(CliError::invalid("invalid_json", "JSON nesting exceeds 64"));
        }
        self.skip_ws();
        match self.peek() {
            Some(b'{') => self.parse_object(depth + 1),
            Some(b'[') => self.parse_array(depth + 1),
            Some(b'"') => self.parse_string().map(|_| ()),
            Some(b't') => self.expect_lit(b"true"),
            Some(b'f') => self.expect_lit(b"false"),
            Some(b'n') => Err(CliError::invalid(
                "null_forbidden",
                "JSON null is forbidden",
            )),
            Some(b'-' | b'0'..=b'9') => self.parse_number(),
            _ => Err(CliError::invalid(
                "invalid_json",
                "unexpected token in JSON",
            )),
        }
    }
    fn expect_lit(&mut self, lit: &[u8]) -> Result<(), CliError> {
        if self.bytes[self.pos..].starts_with(lit) {
            self.pos += lit.len();
            Ok(())
        } else {
            Err(CliError::invalid("invalid_json", "invalid literal in JSON"))
        }
    }
    fn parse_object(&mut self, depth: usize) -> Result<(), CliError> {
        self.pos += 1;
        self.skip_ws();
        let mut keys = HashSet::new();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Ok(());
        }
        loop {
            self.skip_ws();
            if self.peek() != Some(b'"') {
                return Err(CliError::invalid("invalid_json", "expected string key"));
            }
            let key = self.parse_string()?;
            if !keys.insert(key.clone()) {
                return Err(CliError::invalid(
                    "duplicate_key",
                    format!("duplicate JSON object key '{key}'"),
                ));
            }
            self.skip_ws();
            if self.peek() != Some(b':') {
                return Err(CliError::invalid("invalid_json", "expected ':'"));
            }
            self.pos += 1;
            self.parse_value(depth)?;
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b'}') => {
                    self.pos += 1;
                    return Ok(());
                }
                _ => return Err(CliError::invalid("invalid_json", "expected ',' or '}'")),
            }
        }
    }
    fn parse_array(&mut self, depth: usize) -> Result<(), CliError> {
        self.pos += 1;
        self.skip_ws();
        if self.peek() == Some(b']') {
            self.pos += 1;
            return Ok(());
        }
        loop {
            self.parse_value(depth)?;
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b']') => {
                    self.pos += 1;
                    return Ok(());
                }
                _ => return Err(CliError::invalid("invalid_json", "expected ',' or ']'")),
            }
        }
    }
    fn parse_string(&mut self) -> Result<String, CliError> {
        let start = self.pos;
        self.pos += 1;
        while self.pos < self.bytes.len() {
            match self.bytes[self.pos] {
                b'"' => {
                    self.pos += 1;
                    let s = std::str::from_utf8(&self.bytes[start..self.pos])
                        .map_err(|_| CliError::invalid("invalid_utf8", "invalid UTF-8 string"))?;
                    return serde_json::from_str::<String>(s).map_err(|e| {
                        CliError::invalid("invalid_json", format!("bad string: {e}"))
                    });
                }
                b'\\' => {
                    self.pos += 2;
                    if self.pos > self.bytes.len() {
                        return Err(CliError::invalid("invalid_json", "unterminated escape"));
                    }
                }
                0..=0x1f => {
                    return Err(CliError::invalid("invalid_json", "unescaped control char"));
                }
                _ => self.pos += 1,
            }
        }
        Err(CliError::invalid("invalid_json", "unterminated string"))
    }
    fn parse_number(&mut self) -> Result<(), CliError> {
        let start = self.pos;
        let negative = self.peek() == Some(b'-');
        if negative {
            self.pos += 1;
        }
        let int_start = self.pos;
        match self.peek() {
            Some(b'0') => self.pos += 1,
            Some(b'1'..=b'9') => {
                while matches!(self.peek(), Some(b'0'..=b'9')) {
                    self.pos += 1;
                }
            }
            _ => return Err(CliError::invalid("invalid_number", "malformed JSON number")),
        }
        let int_part = &self.bytes[int_start..self.pos];
        let mut frac_all_zero = true;
        let mut has_frac = false;
        let mut has_exp = false;
        if self.peek() == Some(b'.') {
            has_frac = true;
            self.pos += 1;
            let frac_start = self.pos;
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                frac_all_zero &= self.bytes[self.pos] == b'0';
                self.pos += 1;
            }
            if self.pos == frac_start {
                return Err(CliError::invalid("invalid_number", "empty fraction"));
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            has_exp = true;
            self.pos += 1;
            let exp_neg = match self.peek() {
                Some(b'-') => {
                    self.pos += 1;
                    true
                }
                Some(b'+') => {
                    self.pos += 1;
                    false
                }
                _ => false,
            };
            let exp_start = self.pos;
            let mut exp_val: i32 = 0;
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                exp_val = exp_val
                    .saturating_mul(10)
                    .saturating_add(i32::from(self.bytes[self.pos] - b'0'));
                self.pos += 1;
            }
            if self.pos == exp_start {
                return Err(CliError::invalid("invalid_number", "empty exponent"));
            }
            if exp_neg {
                exp_val = -exp_val;
            }
            if !(-18..=18).contains(&exp_val) {
                return Err(CliError::invalid(
                    "invalid_number",
                    format!(
                        "exponent out of strict bounds in '{}'",
                        String::from_utf8_lossy(&self.bytes[start..self.pos])
                    ),
                ));
            }
        }
        if negative && int_part == b"0" && frac_all_zero {
            return Err(CliError::invalid(
                "invalid_number",
                "negative zero (-0) is forbidden",
            ));
        }
        if !negative && !has_frac && !has_exp {
            let raw = std::str::from_utf8(int_part).unwrap_or("");
            if raw.parse::<u64>().is_err() {
                return Err(CliError::invalid(
                    "invalid_number",
                    format!("unsigned integer exceeds u64::MAX: '{raw}'"),
                ));
            }
        }
        Ok(())
    }
}
