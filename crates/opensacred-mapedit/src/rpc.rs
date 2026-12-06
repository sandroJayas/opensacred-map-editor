//! A client of the game's remote control (`opensacred-game`'s `remote`, Bevy's Remote Protocol):
//! JSON-RPC 2.0 over HTTP on the loopback, by which the tools reach an editor or a game that runs;
//! and Base64, in which pictures travel in JSON.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use serde_json::{Value, json};

/// Calls `method` with `params` on the remote control at `port` of the loopback, waiting up to
/// `timeout` for its answer; answers its result, or its error as an error.
pub fn call(port: u16, method: &str, params: Value, timeout: Duration) -> Result<Value> {
    let body = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}).to_string();
    let mut stream = TcpStream::connect(("127.0.0.1", port))
        .with_context(|| format!("nothing answers on 127.0.0.1:{port}"))?;
    stream.set_read_timeout(Some(timeout))?;
    write!(
        stream,
        "POST / HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )?;
    let mut answer = Vec::new();
    stream
        .read_to_end(&mut answer)
        .with_context(|| format!("reading the answer of {method}"))?;
    let answer = String::from_utf8_lossy(&answer);
    let (head, mut rest) = answer
        .split_once("\r\n\r\n")
        .ok_or_else(|| anyhow!("an answer of {method} without a body"))?;
    let mut body = String::new();
    if head.to_lowercase().contains("transfer-encoding: chunked") {
        // Chunks: a size in hexadecimal, then that many bytes, until a size of 0.
        while let Some((size, after)) = rest.split_once("\r\n") {
            let size = usize::from_str_radix(size.trim(), 16)
                .with_context(|| format!("a chunk's size {size:?}"))?;
            if size == 0 {
                break;
            }
            let chunk = after
                .get(..size)
                .ok_or_else(|| anyhow!("a chunk shorter than told"))?;
            body.push_str(chunk);
            rest = after.get(size + 2..).unwrap_or("");
        }
    } else {
        body.push_str(rest);
    }
    let reply: Value = serde_json::from_str(body.trim())
        .with_context(|| format!("parsing the answer of {method}"))?;
    if let Some(error) = reply.get("error") {
        let message = error
            .get("message")
            .and_then(Value::as_str)
            .map_or_else(|| error.to_string(), str::to_owned);
        bail!("{message}");
    }
    Ok(reply.get("result").cloned().unwrap_or(Value::Null))
}

const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// `bytes` in Base64, padded.
pub fn base64(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            chunk.get(1).copied().unwrap_or(0),
            chunk.get(2).copied().unwrap_or(0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for (k, shift) in [18, 12, 6, 0].into_iter().enumerate() {
            if k <= chunk.len() {
                let index = usize::try_from((n >> shift) & 63).unwrap_or(0);
                out.push(char::from(ALPHABET[index]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// The bytes of Base64 `text`.
pub fn unbase64(text: &str) -> Result<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    let mut n = 0u32;
    let mut bits = 0;
    for c in text
        .bytes()
        .filter(|c| !c.is_ascii_whitespace() && *c != b'=')
    {
        let value = ALPHABET
            .iter()
            .position(|&a| a == c)
            .ok_or_else(|| anyhow!("{:?} is not Base64", char::from(c)))?;
        n = (n << 6) | u32::try_from(value)?;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(u8::try_from((n >> bits) & 0xFF)?);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_goes_there_and_back() {
        assert_eq!(base64(b"Man"), "TWFu");
        assert_eq!(base64(b"Ma"), "TWE=");
        assert_eq!(base64(b"M"), "TQ==");
        for length in 0..40u8 {
            let bytes: Vec<u8> = (0..length).map(|i| i.wrapping_mul(37)).collect();
            assert_eq!(unbase64(&base64(&bytes)).unwrap(), bytes);
        }
        assert!(unbase64("a!b").is_err());
    }

    #[test]
    fn a_call_with_nothing_listening_says_so() {
        let free = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = free.local_addr().unwrap().port();
        drop(free);
        let error = call(port, "rpc.discover", Value::Null, Duration::from_secs(1)).unwrap_err();
        assert!(error.to_string().contains("nothing answers"));
    }
}
