use anyhow::{Result, bail, ensure};

pub const MAGIC: [u8; 4] = *b"FDCH";
pub const HEADER_LEN: usize = 12;
pub const MAX_STATUS_PAYLOAD: usize = 256;
pub const MAX_REPLY_PAYLOAD: usize = 256 << 10;
pub const MAX_CMD_PAYLOAD: usize = 64 << 10;
pub const MAX_FRAME_PAYLOAD: usize = 16 + (1920 * 1080 * 4);
pub const MAX_PAYLOAD: usize = MAX_FRAME_PAYLOAD;
const MAX_BUFFER_BYTES: usize = HEADER_LEN + MAX_PAYLOAD + (1 << 20);
const MAX_REPLIES_PER_BATCH: usize = 32;
const MAX_WIDTH: u32 = 1920;
const MAX_HEIGHT: u32 = 1080;
const MIN_DIM: u32 = 64;

pub const KIND_STATUS: u8 = 1;
pub const KIND_FRAME: u8 = 2;
pub const KIND_REPLY: u8 = 3;
pub const KIND_TOUCH: u8 = 10;
pub const KIND_KEY: u8 = 11;
pub const KIND_NAV: u8 = 12;
pub const KIND_CMD: u8 = 13;

pub const OP_LIST_APPS: u8 = 1;
pub const OP_LAUNCH_APP: u8 = 2;
pub const OP_STOP_APP: u8 = 3;
pub const OP_INSTALL_BEGIN: u8 = 4;
pub const OP_INSTALL_CHUNK: u8 = 5;
pub const OP_INSTALL_COMMIT: u8 = 6;
pub const OP_UNINSTALL_APP: u8 = 7;
pub const OP_NATIVE_BRIDGE: u8 = 8;
pub const OP_SYNC: u8 = 9;
pub const OP_INSTALL_ABORT: u8 = 10;
pub const OP_NETWORK: u8 = 11;
// Base first, followed by the split sizes, each encoded as a little-endian u64.
pub const OP_INSTALL_SET_BEGIN: u8 = 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum TouchAction {
    Up = 0,
    Down = 1,
    Move = 2,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum NavKey {
    Back = 1,
    Home = 2,
    Recents = 3,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandReply {
    pub req_id: u32,
    pub ok: bool,
    pub body: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GuestMessage {
    Status(String),
    Frame(Frame),
    Reply(CommandReply),
}

#[derive(Debug, Default)]
pub struct ConsoleInbox {
    pub status: Option<String>,
    pub frame: Option<Frame>,
    pub replies: Vec<CommandReply>,
}

impl ConsoleInbox {
    pub fn push(&mut self, msg: GuestMessage) {
        match msg {
            GuestMessage::Status(s) => self.status = Some(s),
            GuestMessage::Frame(f) => self.frame = Some(f),
            GuestMessage::Reply(r) => {
                if self.replies.len() < MAX_REPLIES_PER_BATCH {
                    self.replies.push(r);
                }
            }
        }
    }

    pub fn is_empty(&self) -> bool {
        self.status.is_none() && self.frame.is_none() && self.replies.is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostCommand {
    Touch {
        action: TouchAction,
        x: u32,
        y: u32,
    },
    Key {
        code: u32,
        pressed: bool,
    },
    Nav(NavKey),
    Exec {
        req_id: u32,
        op: u8,
        payload: Vec<u8>,
    },
}

fn encode_packet(kind: u8, payload: &[u8]) -> Result<Vec<u8>> {
    ensure!(
        payload.len() <= MAX_PAYLOAD,
        "channel payload exceeds limit"
    );
    let mut out = Vec::with_capacity(HEADER_LEN + payload.len());
    out.extend_from_slice(&MAGIC);
    out.push(kind);
    out.extend_from_slice(&[0, 0, 0]);
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    out.extend_from_slice(payload);
    Ok(out)
}

pub fn encode_host(cmd: &HostCommand) -> Result<Vec<u8>> {
    match cmd {
        HostCommand::Touch { action, x, y } => {
            let mut p = [0u8; 12];
            p[0] = *action as u8;
            p[4..8].copy_from_slice(&x.to_le_bytes());
            p[8..12].copy_from_slice(&y.to_le_bytes());
            encode_packet(KIND_TOUCH, &p)
        }
        HostCommand::Key { code, pressed } => {
            let mut p = [0u8; 8];
            p[0] = u8::from(*pressed);
            p[4..8].copy_from_slice(&code.to_le_bytes());
            encode_packet(KIND_KEY, &p)
        }
        HostCommand::Nav(nav) => encode_packet(KIND_NAV, &[*nav as u8, 0, 0, 0]),
        HostCommand::Exec {
            req_id,
            op,
            payload,
        } => {
            ensure!(
                payload.len() <= MAX_CMD_PAYLOAD.saturating_sub(8),
                "command payload exceeds limit"
            );
            let mut p = Vec::with_capacity(8 + payload.len());
            p.extend_from_slice(&req_id.to_le_bytes());
            p.push(*op);
            p.extend_from_slice(&[0, 0, 0]);
            p.extend_from_slice(payload);
            encode_packet(KIND_CMD, &p)
        }
    }
}

#[cfg(test)]
pub fn encode_guest(msg: &GuestMessage) -> Result<Vec<u8>> {
    match msg {
        GuestMessage::Status(s) => encode_packet(KIND_STATUS, s.as_bytes()),
        GuestMessage::Frame(f) => {
            let mut p = Vec::with_capacity(16 + f.pixels.len());
            p.extend_from_slice(&f.width.to_le_bytes());
            p.extend_from_slice(&f.height.to_le_bytes());
            p.extend_from_slice(&(f.width * 4).to_le_bytes());
            p.extend_from_slice(&0u32.to_le_bytes());
            p.extend_from_slice(&f.pixels);
            encode_packet(KIND_FRAME, &p)
        }
        GuestMessage::Reply(r) => {
            let mut p = Vec::with_capacity(8 + r.body.len());
            p.extend_from_slice(&r.req_id.to_le_bytes());
            p.push(u8::from(r.ok));
            p.extend_from_slice(&[0, 0, 0]);
            p.extend_from_slice(r.body.as_bytes());
            encode_packet(KIND_REPLY, &p)
        }
    }
}

fn sanitize_single_line(bytes: &[u8], limit: usize) -> String {
    bytes
        .iter()
        .take(limit)
        .map(|&b| {
            if (b' '..=b'~').contains(&b) {
                b as char
            } else {
                ' '
            }
        })
        .collect::<String>()
        .trim()
        .to_owned()
}

fn sanitize_multiline(bytes: &[u8], limit: usize) -> String {
    bytes
        .iter()
        .take(limit)
        .map(|&b| match b {
            b' '..=b'~' | b'\n' => b as char,
            _ => ' ',
        })
        .collect::<String>()
        .trim()
        .to_owned()
}

fn max_payload_for_kind(kind: u8, max_frame_bytes: usize) -> Result<usize> {
    match kind {
        KIND_STATUS => Ok(MAX_STATUS_PAYLOAD),
        KIND_FRAME => Ok(max_frame_bytes),
        KIND_REPLY => Ok(MAX_REPLY_PAYLOAD),
        _ => bail!("unknown guest channel message kind {kind}"),
    }
}

fn decode_frame(payload: &[u8], expected_dims: Option<(u32, u32)>) -> Result<Frame> {
    ensure!(payload.len() >= 16, "truncated frame header");
    let width = u32::from_le_bytes(payload[0..4].try_into()?);
    let height = u32::from_le_bytes(payload[4..8].try_into()?);
    let stride = u32::from_le_bytes(payload[8..12].try_into()?);
    let format = u32::from_le_bytes(payload[12..16].try_into()?);
    ensure!(
        (MIN_DIM..=MAX_WIDTH).contains(&width) && (MIN_DIM..=MAX_HEIGHT).contains(&height),
        "invalid frame dimensions {width}x{height}"
    );
    if let Some((ew, eh)) = expected_dims {
        ensure!(
            width == ew && height == eh,
            "unexpected frame dimensions {width}x{height}, expected {ew}x{eh}"
        );
    }
    ensure!(format == 0, "unsupported frame pixel format {format}");
    let row = (width as usize)
        .checked_mul(4)
        .ok_or_else(|| anyhow::anyhow!("frame row overflow"))?;
    ensure!(stride as usize == row, "unpacked frame stride {stride}");
    let expected = row
        .checked_mul(height as usize)
        .ok_or_else(|| anyhow::anyhow!("frame size overflow"))?;
    ensure!(
        payload.len() == 16 + expected,
        "frame length mismatch: got {}, expected {}",
        payload.len() - 16,
        expected
    );
    Ok(Frame {
        width,
        height,
        pixels: payload[16..].to_vec(),
    })
}

fn decode_guest(
    kind: u8,
    payload: &[u8],
    expected_dims: Option<(u32, u32)>,
) -> Result<GuestMessage> {
    match kind {
        KIND_STATUS => Ok(GuestMessage::Status(sanitize_single_line(
            payload,
            MAX_STATUS_PAYLOAD,
        ))),
        KIND_FRAME => Ok(GuestMessage::Frame(decode_frame(payload, expected_dims)?)),
        KIND_REPLY => {
            ensure!(payload.len() >= 8, "truncated reply header");
            let req_id = u32::from_le_bytes(payload[0..4].try_into()?);
            let ok = payload[4] != 0;
            let body = sanitize_multiline(&payload[8..], MAX_REPLY_PAYLOAD);
            Ok(GuestMessage::Reply(CommandReply { req_id, ok, body }))
        }
        _ => bail!("unknown guest channel message kind {kind}"),
    }
}

pub struct Decoder {
    buf: Vec<u8>,
    expected_dims: Option<(u32, u32)>,
    max_frame_bytes: usize,
}

impl Default for Decoder {
    fn default() -> Self {
        Self {
            buf: Vec::new(),
            expected_dims: None,
            max_frame_bytes: MAX_FRAME_PAYLOAD,
        }
    }
}

impl Decoder {
    pub fn with_expected_frame(width: u32, height: u32) -> Self {
        let pixels = (width as usize)
            .saturating_mul(height as usize)
            .saturating_mul(4);
        Self {
            buf: Vec::new(),
            expected_dims: Some((width, height)),
            max_frame_bytes: 16usize.saturating_add(pixels).min(MAX_FRAME_PAYLOAD),
        }
    }

    pub fn push_into(&mut self, data: &[u8], sink: &mut impl FnMut(GuestMessage)) -> Result<()> {
        ensure!(
            self.buf
                .len()
                .checked_add(data.len())
                .is_some_and(|n| n <= MAX_BUFFER_BYTES),
            "guest channel buffer exceeds limit"
        );
        self.buf.extend_from_slice(data);
        let mut consumed = 0usize;
        while self.buf.len() - consumed >= HEADER_LEN {
            let hdr = &self.buf[consumed..consumed + HEADER_LEN];
            ensure!(hdr[..4] == MAGIC, "invalid guest channel magic");
            ensure!(hdr[5..8] == [0, 0, 0], "invalid guest channel header flags");
            let kind = hdr[4];
            let len = u32::from_le_bytes(hdr[8..12].try_into()?) as usize;
            let limit = max_payload_for_kind(kind, self.max_frame_bytes)?;
            ensure!(len <= limit, "guest channel payload exceeds limit");
            let total = HEADER_LEN
                .checked_add(len)
                .ok_or_else(|| anyhow::anyhow!("guest channel length overflow"))?;
            if self.buf.len() - consumed < total {
                break;
            }
            let payload = &self.buf[consumed + HEADER_LEN..consumed + total];
            let msg = decode_guest(kind, payload, self.expected_dims)?;
            consumed += total;
            sink(msg);
        }
        if consumed > 0 {
            self.buf.drain(..consumed);
        }
        Ok(())
    }

    #[cfg(test)]
    pub fn push(&mut self, data: &[u8]) -> Result<Vec<GuestMessage>> {
        let mut out = Vec::new();
        self.push_into(data, &mut |m| out.push(m))?;
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_chunked_and_back_to_back_guest_messages() -> Result<()> {
        let pixels = vec![0xaa; 64 * 64 * 4];
        let mut wire = Vec::new();
        wire.extend_from_slice(&encode_guest(&GuestMessage::Status(
            "Booting\x1b[31m\n".into(),
        ))?);
        wire.extend_from_slice(&encode_guest(&GuestMessage::Frame(Frame {
            width: 64,
            height: 64,
            pixels: pixels.clone(),
        }))?);
        wire.extend_from_slice(&encode_guest(&GuestMessage::Reply(CommandReply {
            req_id: 7,
            ok: true,
            body: "line1\nline2".into(),
        }))?);

        let mut dec = Decoder::with_expected_frame(64, 64);
        let mut got = Vec::new();
        for chunk in wire.chunks(13) {
            got.extend(dec.push(chunk)?);
        }
        assert_eq!(got.len(), 3);
        assert_eq!(got[0], GuestMessage::Status("Booting [31m".into()));
        assert_eq!(
            got[1],
            GuestMessage::Frame(Frame {
                width: 64,
                height: 64,
                pixels
            })
        );
        assert_eq!(
            got[2],
            GuestMessage::Reply(CommandReply {
                req_id: 7,
                ok: true,
                body: "line1\nline2".into(),
            })
        );

        let mut inbox = ConsoleInbox::default();
        assert!(inbox.is_empty());
        for m in got {
            inbox.push(m);
        }
        assert!(!inbox.is_empty());
        assert_eq!(inbox.status.as_deref(), Some("Booting [31m"));
        assert!(inbox.frame.is_some());
        assert_eq!(inbox.replies.len(), 1);
        Ok(())
    }

    #[test]
    fn encodes_host_commands_and_rejects_malformed_guest_packets() -> Result<()> {
        let touch = encode_host(&HostCommand::Touch {
            action: TouchAction::Down,
            x: 320,
            y: 180,
        })?;
        assert_eq!(&touch[..4], &MAGIC);
        assert_eq!(touch[4], KIND_TOUCH);
        assert_eq!(u32::from_le_bytes(touch[8..12].try_into()?), 12);

        let key = encode_host(&HostCommand::Key {
            code: 30,
            pressed: true,
        })?;
        assert_eq!(key[4], KIND_KEY);

        let nav = encode_host(&HostCommand::Nav(NavKey::Home))?;
        assert_eq!(nav[4], KIND_NAV);

        let exec = encode_host(&HostCommand::Exec {
            req_id: 42,
            op: OP_LAUNCH_APP,
            payload: b"com.mobilechess.gp".to_vec(),
        })?;
        assert_eq!(exec[4], KIND_CMD);
        assert_eq!(u32::from_le_bytes(exec[12..16].try_into()?), 42);
        assert_eq!(exec[16], OP_LAUNCH_APP);
        assert_eq!(&exec[20..], b"com.mobilechess.gp");

        let mut d = Decoder::default();
        assert!(d.push(b"BAD!\x01\0\0\0\0\0\0\0").is_err());

        let mut d = Decoder::default();
        assert!(d.push(b"FDCH\x01\x01\0\0\0\0\0\0").is_err());

        let mut d = Decoder::default();
        let mut over_status = Vec::from(MAGIC);
        over_status.extend_from_slice(&[KIND_STATUS, 0, 0, 0]);
        over_status.extend_from_slice(&300u32.to_le_bytes());
        assert!(d.push(&over_status).is_err());

        let mut d = Decoder::with_expected_frame(640, 360);
        let wrong_dim = encode_guest(&GuestMessage::Frame(Frame {
            width: 64,
            height: 64,
            pixels: vec![0; 64 * 64 * 4],
        }))?;
        assert!(d.push(&wrong_dim).is_err());

        let mut d = Decoder::default();
        let bad_kind = encode_packet(99, &[])?;
        assert!(d.push(&bad_kind).is_err());

        Ok(())
    }
}
