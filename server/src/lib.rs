//! Derpy localhost sink for the Claude usage scraper. Zero dependencies.
//!
//! POST any JSON body -> appended as one element of a JSON array on disk.
//! GET            -> returns the current file (or `[]`).
//! OPTIONS        -> CORS preflight.
//!
//! Config resolution (highest wins): env (LOCAL_EXT_PORT / LOCAL_EXT_OUT),
//! then the key=value config file, then built-in defaults.
//! <home> = $HOME, else %USERPROFILE% (Windows), else ".".

use std::env;
use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};

pub fn home() -> PathBuf {
    env::var("HOME")
        .or_else(|_| env::var("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("."))
}

pub fn base_dir() -> PathBuf {
    home().join(".local").join("local-ext")
}

pub fn config_path() -> PathBuf {
    env::var("LOCAL_EXT_CONFIG")
        .map(PathBuf::from)
        .unwrap_or_else(|_| base_dir().join("config.conf"))
}

/// Parse the key=value config file. Lines starting with '#' are comments.
pub fn read_conf() -> Vec<(String, String)> {
    let mut out = Vec::new();
    if let Ok(s) = fs::read_to_string(config_path()) {
        for line in s.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if let Some((k, v)) = line.split_once('=') {
                out.push((k.trim().to_string(), v.trim().to_string()));
            }
        }
    }
    out
}

pub fn conf_get<'a>(conf: &'a [(String, String)], key: &str) -> Option<&'a str> {
    conf.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
}

pub fn out_path(conf: &[(String, String)]) -> PathBuf {
    if let Ok(p) = env::var("LOCAL_EXT_OUT") {
        return PathBuf::from(p);
    }
    if let Some(a) = env::args().nth(1) {
        return PathBuf::from(a);
    }
    if let Some(p) = conf_get(conf, "out") {
        return PathBuf::from(p);
    }
    base_dir().join("claude_usage.json")
}

pub fn port(conf: &[(String, String)]) -> u16 {
    env::var("LOCAL_EXT_PORT")
        .ok()
        .and_then(|s| s.parse().ok())
        .or_else(|| conf_get(conf, "port").and_then(|s| s.parse().ok()))
        .unwrap_or(7777)
}

/// Write a default config file on first run so it is easy to find and edit.
pub fn ensure_config(port: u16, out: &Path) {
    let p = config_path();
    if p.exists() {
        return;
    }
    if let Some(d) = p.parent() {
        let _ = fs::create_dir_all(d);
    }
    let body = format!(
        "# local-ext config — the server and the egui viewer both read this.\n\
         # Env vars (LOCAL_EXT_PORT, LOCAL_EXT_OUT) override the server.\n\
         port={port}\n\
         out={out}\n\
         target_url=https://claude.ai/new#settings/usage\n\
         server_url=http://localhost:{port}/usage\n\
         interval_minutes=1\n",
        out = out.display()
    );
    let _ = fs::write(&p, body);
}

/// Bind and serve forever. Returns Err only if the port can't be bound
/// (e.g. another instance is already serving) so callers can decide.
pub fn serve(port: u16, out: PathBuf) -> std::io::Result<()> {
    if let Some(dir) = out.parent() {
        let _ = fs::create_dir_all(dir);
    }
    let addr = format!("127.0.0.1:{port}");
    let listener = TcpListener::bind(&addr)?;
    eprintln!("local-ext-server  http://{addr}  ->  {}", out.display());
    for stream in listener.incoming() {
        match stream {
            Ok(s) => {
                if let Err(e) = handle(s, &out) {
                    eprintln!("conn error: {e}");
                }
            }
            Err(e) => eprintln!("accept error: {e}"),
        }
    }
    Ok(())
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

fn handle(mut s: TcpStream, out: &Path) -> std::io::Result<()> {
    let mut buf: Vec<u8> = Vec::with_capacity(8192);
    let mut tmp = [0u8; 8192];

    // Read until end of headers.
    let header_end = loop {
        if let Some(pos) = find(&buf, b"\r\n\r\n") {
            break pos + 4;
        }
        let n = s.read(&mut tmp)?;
        if n == 0 {
            return Ok(()); // peer closed before sending full headers
        }
        buf.extend_from_slice(&tmp[..n]);
        if buf.len() > (1 << 20) {
            return respond(&mut s, 413, "Payload Too Large", "");
        }
    };

    let head = String::from_utf8_lossy(&buf[..header_end]);
    let mut lines = head.lines();
    let req_line = lines.next().unwrap_or("");
    let mut req_parts = req_line.split_whitespace();
    let method = req_parts.next().unwrap_or("");
    let path = req_parts.next().unwrap_or("/");

    let mut content_len = 0usize;
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            if k.eq_ignore_ascii_case("content-length") {
                content_len = v.trim().parse().unwrap_or(0);
            }
        }
    }

    if method.eq_ignore_ascii_case("OPTIONS") {
        return respond(&mut s, 204, "No Content", "");
    }
    if method.eq_ignore_ascii_case("GET") {
        if path.starts_with("/config") {
            // config.conf as JSON, so the extension can treat it as the source of truth
            return respond(&mut s, 200, "OK", &config_json());
        }
        let body = fs::read_to_string(out).unwrap_or_else(|_| "[]".into());
        return respond(&mut s, 200, "OK", &body);
    }
    if !method.eq_ignore_ascii_case("POST") {
        return respond(&mut s, 405, "Method Not Allowed", "");
    }

    // Read the body up to Content-Length.
    let mut body = buf[header_end..].to_vec();
    while body.len() < content_len {
        let n = s.read(&mut tmp)?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&tmp[..n]);
    }
    if content_len > 0 {
        body.truncate(content_len);
    }

    let record = String::from_utf8_lossy(&body).trim().to_string();
    append_record(out, &record)?;
    eprintln!("appended {} bytes -> {}", record.len(), out.display());
    respond(&mut s, 200, "OK", "{\"ok\":true}")
}

fn json_str(s: &str) -> String {
    let mut o = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"),
            '\t' => o.push_str("\\t"),
            _ => o.push(c),
        }
    }
    o.push('"');
    o
}

/// config.conf serialized as a flat JSON object of string -> string.
fn config_json() -> String {
    let conf = read_conf();
    let mut s = String::from("{");
    for (i, (k, v)) in conf.iter().enumerate() {
        if i > 0 {
            s.push(',');
        }
        s.push_str(&json_str(k));
        s.push(':');
        s.push_str(&json_str(v));
    }
    s.push('}');
    s
}

/// Keep the file as a valid JSON array by string-splicing, no JSON parser needed.
fn append_record(out: &Path, record: &str) -> std::io::Result<()> {
    let record = if record.is_empty() { "null" } else { record };
    let existing = fs::read_to_string(out).unwrap_or_default();
    let trimmed = existing.trim();

    let next = if trimmed.is_empty() || !trimmed.starts_with('[') {
        format!("[\n{}\n]\n", record)
    } else {
        // Drop the closing ']' and append a new element.
        let inner = trimmed.trim_end();
        let inner = inner.strip_suffix(']').unwrap_or(inner).trim_end();
        if inner == "[" {
            format!("[\n{}\n]\n", record)
        } else {
            format!("{},\n{}\n]\n", inner, record)
        }
    };
    fs::write(out, next)
}

fn respond(s: &mut TcpStream, code: u16, status: &str, body: &str) -> std::io::Result<()> {
    let resp = format!(
        "HTTP/1.1 {code} {status}\r\n\
         Access-Control-Allow-Origin: *\r\n\
         Access-Control-Allow-Methods: POST, GET, OPTIONS\r\n\
         Access-Control-Allow-Headers: Content-Type\r\n\
         Content-Type: application/json\r\n\
         Content-Length: {}\r\n\
         Connection: close\r\n\
         \r\n{body}",
        body.len()
    );
    s.write_all(resp.as_bytes())?;
    s.flush()
}
