//! The little of the DevTools protocol the sign-in window needs: a WebSocket to a browser on
//! 127.0.0.1 and one command at a time.
use crate::Result;
use serde_json::{Value, json};
use std::{
    io::{Read, Write},
    net::{Ipv4Addr, TcpStream},
    time::Duration,
};

/// Far more than any cookie jar.
const LIMIT: usize = 64 << 20;

pub struct Cdp {
    stream: TcpStream,
    id: u64,
}

impl Cdp {
    pub fn connect(port: u16, path: &str) -> Result<Self> {
        let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port))?;
        stream.set_read_timeout(Some(Duration::from_secs(10)))?;
        stream.set_write_timeout(Some(Duration::from_secs(10)))?;
        // The key only has to be well formed; nothing here relies on the server's proof of it.
        write!(
            stream,
            "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
             Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n"
        )?;
        let mut head = Vec::new();
        while !head.ends_with(b"\r\n\r\n") {
            let mut byte = [0];
            stream.read_exact(&mut byte)?;
            head.push(byte[0]);
            if head.len() > 8192 {
                return Err("the browser's debugging port answered oddly".into());
            }
        }
        if !head.starts_with(b"HTTP/1.1 101") {
            return Err("the browser refused the debugging connection".into());
        }
        Ok(Self { stream, id: 0 })
    }

    /// Sends one command and returns its result.
    pub fn call(&mut self, method: &str) -> Result<Value> {
        self.id += 1;
        let request = json!({"id": self.id, "method": method}).to_string();
        self.send(0x1, request.as_bytes())?;
        loop {
            let answer: Value = serde_json::from_slice(&self.message()?)?;
            if answer["id"].as_u64() != Some(self.id) {
                continue;
            }
            if let Some(message) = answer["error"]["message"].as_str() {
                return Err(format!("the browser answered {method} with: {message}").into());
            }
            return Ok(answer["result"].clone());
        }
    }

    /// A client's frames must be masked; a mask of zeros leaves the payload as it is.
    fn send(&mut self, opcode: u8, payload: &[u8]) -> Result<()> {
        let mut frame = vec![0x80 | opcode];
        match payload.len() {
            n if n < 126 => frame.push(0x80 | u8::try_from(n).map_err(|_| "command too long")?),
            n => {
                let n = u16::try_from(n).map_err(|_| "command too long")?;
                frame.push(0x80 | 126);
                frame.extend(n.to_be_bytes());
            }
        }
        frame.extend([0; 4]);
        frame.extend(payload);
        Ok(self.stream.write_all(&frame)?)
    }

    fn read<const N: usize>(&mut self) -> Result<[u8; N]> {
        let mut bytes = [0; N];
        self.stream.read_exact(&mut bytes)?;
        Ok(bytes)
    }

    fn message(&mut self) -> Result<Vec<u8>> {
        let mut message = Vec::new();
        loop {
            let [first, second] = self.read::<2>()?;
            let length = match second & 0x7f {
                126 => u64::from(u16::from_be_bytes(self.read()?)),
                127 => u64::from_be_bytes(self.read()?),
                n => u64::from(n),
            };
            let length = usize::try_from(length)
                .ok()
                .filter(|n| n.saturating_add(message.len()) <= LIMIT && second & 0x80 == 0)
                .ok_or("the browser sent a frame that cannot be read")?;
            let mut payload = vec![0; length];
            self.stream.read_exact(&mut payload)?;
            match first & 0x0f {
                0x8 => return Err("the browser closed the connection".into()),
                0x9 => self.send(0xa, &payload)?,
                0xa => {}
                _ => {
                    message.extend(payload);
                    if first & 0x80 != 0 {
                        return Ok(message);
                    }
                }
            }
        }
    }
}
