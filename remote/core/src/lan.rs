//! One authenticated Noise connection per LAN RPC, using the saved pairing token as a PSK.
use anyhow::{ensure, Context, Result};
use sha2::{Digest, Sha256};
use std::{
    io::{self, Cursor, Read, Write},
    net::{Ipv4Addr, TcpStream},
    time::{Duration, Instant},
};

pub const SERVICE_TYPE: &str = "_rtc-sleeper._tcp.local.";
pub const PORT: u16 = 48189;
pub const DISCOVERY_WINDOW: Duration = Duration::from_millis(500);
const PROTOCOL: &str = "Noise_NNpsk0_25519_ChaChaPoly_SHA256";
const MAGIC: &[u8; 5] = b"RTCL\x01";
const HANDSHAKE_SIZE: usize = 48; // Ephemeral public key and authentication tag.
const MAX_RECORD: usize = 16 * 1024;
const TAG_SIZE: usize = 16;

pub fn is_local_address(ip: Ipv4Addr) -> bool {
    ip.is_private() || ip.is_link_local()
}

pub struct LanKey([u8; 32]);

impl LanKey {
    pub fn from_token(token: &str) -> Result<Self> {
        let mut key = [0; 32];
        hex::decode_to_slice(token, &mut key).context("Invalid LAN pairing credential")?;
        Ok(Self(key))
    }

    pub fn lookup_id(&self) -> [u8; 16] {
        let mut digest = Sha256::new();
        digest.update(b"RTC Sleeper LAN v1 key lookup");
        digest.update(self.0);
        digest.finalize()[..16].try_into().unwrap()
    }

    fn handshake(&self) -> Result<snow::Builder<'_>> {
        Ok(snow::Builder::new(PROTOCOL.parse()?)
            .prologue(MAGIC)?
            .psk(0, &self.0)?)
    }
}

struct DeadlineSocket {
    socket: TcpStream,
    deadline: Instant,
}

impl DeadlineSocket {
    fn time_left(&self) -> io::Result<Duration> {
        self.deadline
            .checked_duration_since(Instant::now())
            .filter(|left| !left.is_zero())
            .ok_or_else(|| io::Error::new(io::ErrorKind::TimedOut, "LAN deadline elapsed"))
    }
}

impl Read for DeadlineSocket {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.socket.set_read_timeout(Some(self.time_left()?))?;
        self.socket.read(buf)
    }
}

impl Write for DeadlineSocket {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.socket.set_write_timeout(Some(self.time_left()?))?;
        self.socket.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.socket.flush()
    }
}

/// A byte stream over size-limited Noise records. The caller uses the existing JSON RPC.
pub struct SecureStream {
    socket: DeadlineSocket,
    state: snow::TransportState,
    pending: Cursor<Vec<u8>>,
}

impl SecureStream {
    pub fn connect(socket: TcpStream, key: &LanKey, deadline: Instant) -> Result<Self> {
        socket.set_nodelay(true)?;
        let mut socket = DeadlineSocket { socket, deadline };
        let mut state = key.handshake()?.build_initiator()?;
        let mut packet = [0; MAGIC.len() + 16 + HANDSHAKE_SIZE];
        packet[..MAGIC.len()].copy_from_slice(MAGIC);
        packet[MAGIC.len()..MAGIC.len() + 16].copy_from_slice(&key.lookup_id());
        let size = state.write_message(&[], &mut packet[MAGIC.len() + 16..])?;
        ensure!(size == HANDSHAKE_SIZE, "Invalid LAN handshake");
        socket.write_all(&packet)?;
        let mut answer = [0; HANDSHAKE_SIZE];
        socket.read_exact(&mut answer)?;
        ensure!(
            state.read_message(&answer, &mut [])? == 0,
            "Invalid LAN handshake"
        );
        Self::finish(socket, state)
    }

    pub fn accept(
        socket: TcpStream,
        deadline: Instant,
        token_for_id: impl FnOnce(&[u8; 16]) -> Option<String>,
    ) -> Result<(Self, String)> {
        socket.set_nodelay(true)?;
        let mut socket = DeadlineSocket { socket, deadline };
        let mut packet = [0; MAGIC.len() + 16 + HANDSHAKE_SIZE];
        socket.read_exact(&mut packet)?;
        ensure!(&packet[..MAGIC.len()] == MAGIC, "Unknown LAN protocol");
        let lookup_id = packet[MAGIC.len()..MAGIC.len() + 16].try_into().unwrap();
        let token = token_for_id(lookup_id).context("Unknown LAN peer")?;
        let key = LanKey::from_token(&token)?;
        ensure!(&key.lookup_id() == lookup_id, "Invalid LAN peer");
        let mut state = key.handshake()?.build_responder()?;
        ensure!(
            state.read_message(&packet[MAGIC.len() + 16..], &mut [])? == 0,
            "Invalid LAN handshake"
        );
        let mut answer = [0; HANDSHAKE_SIZE];
        let size = state.write_message(&[], &mut answer)?;
        ensure!(size == HANDSHAKE_SIZE, "Invalid LAN handshake");
        socket.write_all(&answer)?;
        Ok((Self::finish(socket, state)?, token))
    }

    fn finish(socket: DeadlineSocket, state: snow::HandshakeState) -> Result<Self> {
        Ok(Self {
            socket,
            state: state.into_transport_mode()?,
            pending: Cursor::new(Vec::new()),
        })
    }

    pub fn set_deadline(&mut self, deadline: Instant) {
        self.socket.deadline = deadline;
    }
}

impl Read for SecureStream {
    fn read(&mut self, output: &mut [u8]) -> io::Result<usize> {
        let read = self.pending.read(output)?;
        if read != 0 || output.is_empty() {
            return Ok(read);
        }
        let mut header = [0; 2];
        self.socket.read_exact(&mut header)?;
        let size = usize::from(u16::from_be_bytes(header));
        if !(TAG_SIZE + 1..=MAX_RECORD + TAG_SIZE).contains(&size) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Invalid LAN record size",
            ));
        }
        let mut encrypted = [0; MAX_RECORD + TAG_SIZE];
        self.socket.read_exact(&mut encrypted[..size])?;
        let plaintext = self.pending.get_mut();
        plaintext.resize(size - TAG_SIZE, 0);
        self.state
            .read_message(&encrypted[..size], plaintext)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        self.pending.set_position(0);
        self.pending.read(output)
    }
}

impl Write for SecureStream {
    fn write(&mut self, input: &[u8]) -> io::Result<usize> {
        if input.is_empty() {
            return Ok(0);
        }
        let size = input.len().min(MAX_RECORD);
        let mut frame = [0; 2 + MAX_RECORD + TAG_SIZE];
        let encrypted = self
            .state
            .write_message(&input[..size], &mut frame[2..])
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        frame[..2].copy_from_slice(&(encrypted as u16).to_be_bytes());
        self.socket.write_all(&frame[..2 + encrypted])?;
        Ok(size)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.socket.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    #[test]
    fn authenticates_and_transports_multiple_records() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let address = listener.local_addr().unwrap();
        let token = "a3".repeat(32);
        let key = LanKey::from_token(&token).unwrap();
        let server = std::thread::spawn(move || {
            let (socket, _) = listener.accept().unwrap();
            let (mut stream, _) =
                SecureStream::accept(socket, Instant::now() + Duration::from_secs(2), |_| {
                    Some(token)
                })
                .unwrap();
            let mut request = [0; 6];
            stream.read_exact(&mut request).unwrap();
            assert_eq!(&request, b"status");
            stream.write_all(&vec![7; MAX_RECORD * 3]).unwrap();
        });
        let mut client = SecureStream::connect(
            TcpStream::connect(address).unwrap(),
            &key,
            Instant::now() + Duration::from_secs(2),
        )
        .unwrap();
        client.write_all(b"status").unwrap();
        let mut response = vec![0; MAX_RECORD * 3];
        client.read_exact(&mut response).unwrap();
        assert_eq!(response, vec![7; MAX_RECORD * 3]);
        server.join().unwrap();
    }

    #[test]
    fn rejects_an_unknown_key_and_bounds_a_silent_peer() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let address = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (socket, _) = listener.accept().unwrap();
            assert!(
                SecureStream::accept(socket, Instant::now() + Duration::from_secs(2), |_| Some(
                    "a3".repeat(32)
                ),)
                .is_err()
            );
            let (_silent, _) = listener.accept().unwrap();
            std::thread::sleep(Duration::from_millis(350));
        });
        let key = LanKey::from_token(&"c9".repeat(32)).unwrap();
        assert!(SecureStream::connect(
            TcpStream::connect(address).unwrap(),
            &key,
            Instant::now() + Duration::from_secs(2),
        )
        .is_err());
        let error = SecureStream::connect(
            TcpStream::connect(address).unwrap(),
            &key,
            Instant::now() + Duration::from_millis(100),
        )
        .err()
        .expect("silent peer cannot authenticate");
        assert!(error.downcast_ref::<io::Error>().is_some());
        server.join().unwrap();
    }
}
