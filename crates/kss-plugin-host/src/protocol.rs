//! 親プロセス（ホスト）と隔離ワーカープロセスの間のフレーム指向バイナリプロトコル。
//!
//! すべてリトルエンディアン。リクエストは `kind: u32, len: u32, payload`、
//! レスポンスは `status: u8, len: u32, payload`。最大ペイロード長で
//! 壊れたフレームによる過大確保を防ぐ。

use std::io::{self, Read, Write};

use crate::types::PluginEvent;

pub(crate) const CMD_LOAD: u32 = 1;
pub(crate) const CMD_PROCESS: u32 = 2;
pub(crate) const CMD_SAVE_STATE: u32 = 3;
pub(crate) const CMD_LOAD_STATE: u32 = 4;
pub(crate) const CMD_SET_PARAM: u32 = 5;
pub(crate) const CMD_SIMULATE_CRASH: u32 = 6;
pub(crate) const CMD_SHUTDOWN: u32 = 7;
pub(crate) const CMD_LIST_PARAMS: u32 = 8;
pub(crate) const CMD_GET_PARAM_STRING: u32 = 9;
pub(crate) const CMD_LIST_PROGRAMS: u32 = 10;
pub(crate) const CMD_SELECT_PROGRAM: u32 = 11;
pub(crate) const CMD_SET_BYPASS: u32 = 12;
pub(crate) const CMD_LIST_BUSES: u32 = 13;
pub(crate) const CMD_OPEN_EDITOR: u32 = 14;
pub(crate) const CMD_CLOSE_EDITOR: u32 = 15;

pub(crate) const MAX_PAYLOAD: usize = 64 * 1024 * 1024;

pub(crate) fn write_request(w: &mut impl Write, kind: u32, payload: &[u8]) -> io::Result<()> {
    let len = u32::try_from(payload.len())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "payload too large"))?;
    w.write_all(&kind.to_le_bytes())?;
    w.write_all(&len.to_le_bytes())?;
    w.write_all(payload)?;
    w.flush()
}

pub(crate) fn read_request(r: &mut impl Read) -> io::Result<Option<(u32, Vec<u8>)>> {
    let mut head = [0u8; 8];
    match r.read_exact(&mut head) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e),
    }
    let kind = u32::from_le_bytes([head[0], head[1], head[2], head[3]]);
    let len = u32::from_le_bytes([head[4], head[5], head[6], head[7]]) as usize;
    if len > MAX_PAYLOAD {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("request payload too large: {len}"),
        ));
    }
    let mut payload = vec![0u8; len];
    r.read_exact(&mut payload)?;
    Ok(Some((kind, payload)))
}

pub(crate) fn write_response(w: &mut impl Write, status: u8, payload: &[u8]) -> io::Result<()> {
    let len = u32::try_from(payload.len())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "payload too large"))?;
    w.write_all(&[status])?;
    w.write_all(&len.to_le_bytes())?;
    w.write_all(payload)?;
    w.flush()
}

pub(crate) fn read_response(r: &mut impl Read) -> io::Result<(u8, Vec<u8>)> {
    let mut head = [0u8; 5];
    r.read_exact(&mut head)?;
    let status = head[0];
    let len = u32::from_le_bytes([head[1], head[2], head[3], head[4]]) as usize;
    if len > MAX_PAYLOAD {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("response payload too large: {len}"),
        ));
    }
    let mut payload = vec![0u8; len];
    r.read_exact(&mut payload)?;
    Ok((status, payload))
}

pub(crate) fn put_u16(buf: &mut Vec<u8>, v: u16) {
    buf.extend_from_slice(&v.to_le_bytes());
}
pub(crate) fn put_u32(buf: &mut Vec<u8>, v: u32) {
    buf.extend_from_slice(&v.to_le_bytes());
}
pub(crate) fn put_f64(buf: &mut Vec<u8>, v: f64) {
    buf.extend_from_slice(&v.to_bits().to_le_bytes());
}
pub(crate) fn put_str(buf: &mut Vec<u8>, s: &str) {
    let len = u16::try_from(s.len()).unwrap_or(u16::MAX);
    let truncated = &s.as_bytes()[..s.len().min(len as usize)];
    put_u16(buf, truncated.len() as u16);
    buf.extend_from_slice(truncated);
}
pub(crate) fn put_bytes(buf: &mut Vec<u8>, bytes: &[u8]) {
    put_u32(buf, bytes.len() as u32);
    buf.extend_from_slice(bytes);
}

pub(crate) struct Cursor<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Cursor<'a> {
    pub(crate) fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    fn take(&mut self, n: usize) -> io::Result<&'a [u8]> {
        let end = self
            .pos
            .checked_add(n)
            .filter(|&e| e <= self.data.len())
            .ok_or_else(|| io::Error::new(io::ErrorKind::UnexpectedEof, "truncated payload"))?;
        let slice = &self.data[self.pos..end];
        self.pos = end;
        Ok(slice)
    }

    pub(crate) fn u8(&mut self) -> io::Result<u8> {
        Ok(self.take(1)?[0])
    }
    pub(crate) fn u16(&mut self) -> io::Result<u16> {
        let b = self.take(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }
    pub(crate) fn u32(&mut self) -> io::Result<u32> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
    pub(crate) fn i32(&mut self) -> io::Result<i32> {
        Ok(self.u32()? as i32)
    }
    pub(crate) fn u64(&mut self) -> io::Result<u64> {
        let b = self.take(8)?;
        Ok(u64::from_le_bytes([
            b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
        ]))
    }
    pub(crate) fn f64(&mut self) -> io::Result<f64> {
        let b = self.take(8)?;
        Ok(f64::from_bits(u64::from_le_bytes([
            b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
        ])))
    }
    pub(crate) fn string(&mut self) -> io::Result<String> {
        let len = self.u16()? as usize;
        let b = self.take(len)?;
        String::from_utf8(b.to_vec())
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "invalid utf-8 string"))
    }
    pub(crate) fn bytes(&mut self) -> io::Result<&'a [u8]> {
        let len = self.u32()? as usize;
        if len > MAX_PAYLOAD {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "embedded bytes too large",
            ));
        }
        self.take(len)
    }
    pub(crate) fn remaining(&self) -> &'a [u8] {
        &self.data[self.pos..]
    }
}

pub(crate) fn encode_events(buf: &mut Vec<u8>, events: &[PluginEvent]) {
    put_u32(buf, events.len() as u32);
    for event in events {
        put_u32(buf, event.frame);
        match event.kind {
            crate::types::PluginEventKind::NoteOn { note, velocity } => {
                buf.push(1);
                buf.push(note);
                buf.push(velocity);
            }
            crate::types::PluginEventKind::NoteOff { note } => {
                buf.push(2);
                buf.push(note);
                buf.push(0);
            }
        }
    }
}

pub(crate) fn decode_events(c: &mut Cursor<'_>) -> io::Result<Vec<PluginEvent>> {
    let count = c.u32()? as usize;
    if count > 1_000_000 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "too many events",
        ));
    }
    let mut events = Vec::with_capacity(count);
    for _ in 0..count {
        let frame = c.u32()?;
        let kind_code = c.take(1)?[0];
        let note = c.take(1)?[0];
        let velocity = c.take(1)?[0];
        let kind = match kind_code {
            1 => crate::types::PluginEventKind::NoteOn { note, velocity },
            2 => crate::types::PluginEventKind::NoteOff { note },
            other => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("unknown event kind {other}"),
                ));
            }
        };
        events.push(PluginEvent { frame, kind });
    }
    Ok(events)
}
