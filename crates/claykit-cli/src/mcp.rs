//! Model Context Protocol server over stdio (newline-delimited JSON-RPC).
//! The protocol and tools live in `claykit::mcp`; this file provides file
//! access relative to the working directory and the stdio loop.

use claykit::lang;
use claykit::mcp::{self, McpHost};
use std::io::{BufRead, Write};

struct CwdHost;

impl lang::Host for CwdHost {
    fn read_file(&self, path: &str) -> Result<Vec<u8>, String> {
        std::fs::read(path).map_err(|e| format!("cannot read {}: {}", path, e))
    }
}

impl McpHost for CwdHost {
    fn write_file(&self, path: &str, data: &[u8]) -> Result<(), String> {
        std::fs::write(path, data).map_err(|e| format!("cannot write {}: {}", path, e))
    }
}

pub fn handle_line(msg: &str) -> Option<String> {
    mcp::handle(msg, &CwdHost)
}

pub fn serve() {
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        if let Some(resp) = handle_line(&line) {
            let mut out = stdout.lock();
            let _ = writeln!(out, "{}", resp);
            let _ = out.flush();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use claykit::json::Json;

    #[test]
    fn protocol_roundtrip() {
        let r = handle_line(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}"#).unwrap();
        assert!(r.contains("\"serverInfo\"") && r.contains("2025-06-18"), "{}", r);
        assert!(handle_line(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#).is_none());
        let r = handle_line(r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#).unwrap();
        let j = Json::parse(&r).unwrap();
        let tools = j.get("result").unwrap().get("tools").unwrap().as_arr().unwrap();
        assert!(tools.len() <= 5);
        let r = handle_line(
            r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"run","arguments":{"source":"part a = cube(10)\nassert a.volume == 1000"}}}"#,
        )
        .unwrap();
        assert!(r.contains("volume 1000") && r.contains("\"isError\":false"), "{}", r);
        let r = handle_line(r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"render","arguments":{"source":"part a = cube(10)"}}}"#).unwrap();
        assert!(r.contains("image/png"), "{}", &r[..200.min(r.len())]);
        let r = handle_line(r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"run","arguments":{"source":"part a = cub(10)"}}}"#).unwrap();
        assert!(r.contains("\"isError\":true") && r.contains("did you mean"), "{}", r);
        assert_eq!(claykit::mcp::b64(b"Man"), "TWFu");
        assert_eq!(claykit::mcp::b64(b"Ma"), "TWE=");
    }
}
