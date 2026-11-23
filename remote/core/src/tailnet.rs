//! Embedded official libtailscale (Go/tsnet), dynamically linked behind a Rust API.
use anyhow::{bail, ensure, Context, Result};
use libloading::Library;
use serde_json::Value;
use std::{
    ffi::{CStr, CString},
    io::{Read, Write},
    os::{
        fd::{FromRawFd, RawFd},
        raw::{c_char, c_int},
    },
    path::Path,
    sync::Arc,
    time::Duration,
};

/// Refuse to load a native library that other users could have replaced.
fn verify_library(path: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let meta = std::fs::metadata(path).context("Embedded Tailscale library is missing")?;
    ensure!(meta.is_file(), "Embedded Tailscale library is not a file");
    ensure!(
        meta.permissions().mode() & 0o022 == 0,
        "Embedded Tailscale library must not be group or world writable"
    );
    Ok(())
}

pub struct TailNode {
    lib: Arc<Library>,
    id: c_int,
}
impl TailNode {
    pub fn new(library: &Path, state: &Path, name: &str) -> Result<Arc<Self>> {
        Self::create(library, state, name, None)
    }
    pub fn new_android(
        library: &Path,
        state: &Path,
        name: &str,
        network: &str,
    ) -> Result<Arc<Self>> {
        Self::create(library, state, name, Some(network))
    }
    fn create(
        library: &Path,
        state: &Path,
        name: &str,
        network: Option<&str>,
    ) -> Result<Arc<Self>> {
        verify_library(library)?;
        std::fs::create_dir_all(state)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(state, std::fs::Permissions::from_mode(0o700))?;
        }
        // A Go c-shared runtime must stay mapped until the process exits.
        let loaded = unsafe {
            libloading::os::unix::Library::open(Some(library), libc::RTLD_NOW | libc::RTLD_NODELETE)
        }
        .context("Embedded Tailscale library is missing")?;
        let lib = Arc::new(Library::from(loaded));
        let directory = CString::new(state.to_string_lossy().as_bytes())?;
        let configured = unsafe {
            lib.get::<unsafe extern "C" fn(*const c_char) -> c_int>(b"RtcStateDir\0")?(
                directory.as_ptr(),
            )
        };
        ensure!(
            configured == 0,
            "Cannot initialize private Tailscale storage"
        );
        let id = unsafe { lib.get::<unsafe extern "C" fn() -> c_int>(b"tailscale_new\0")?() };
        let node = Arc::new(Self { lib, id });
        if let Some(snapshot) = network {
            node.update_android_network(snapshot)?;
        }
        unsafe {
            node.lib.get::<unsafe extern "C" fn(c_int)>(b"RtcQuiet\0")?(id);
        }
        node.set("tailscale_set_dir", &state.to_string_lossy())?;
        node.set("tailscale_set_hostname", name)?;
        unsafe {
            node.lib
                .get::<unsafe extern "C" fn(c_int, c_int) -> c_int>(b"tailscale_set_logfd\0")?(
                id, -1,
            );
        }
        let rc = unsafe {
            node.lib
                .get::<unsafe extern "C" fn(c_int) -> c_int>(b"tailscale_start\0")?(id)
        };
        node.check(rc)?;
        Ok(node)
    }
    pub fn update_android_network(&self, snapshot: &str) -> Result<()> {
        let snapshot = CString::new(snapshot)?;
        let rc = unsafe {
            self.lib
                .get::<unsafe extern "C" fn(c_int, *const c_char) -> c_int>(
                    b"RtcAndroidNetwork\0",
                )?(self.id, snapshot.as_ptr())
        };
        ensure!(rc == 0, "Cannot read Android network interfaces");
        Ok(())
    }
    fn check(&self, rc: c_int) -> Result<()> {
        if rc != 0 {
            let mut buf = [0 as c_char; 2048];
            unsafe {
                self.lib
                    .get::<unsafe extern "C" fn(c_int, *mut c_char, usize) -> c_int>(
                        b"tailscale_errmsg\0",
                    )?(self.id, buf.as_mut_ptr(), buf.len());
                bail!(
                    "Tailscale: {}",
                    CStr::from_ptr(buf.as_ptr()).to_string_lossy()
                );
            }
        }
        Ok(())
    }
    fn set(&self, name: &str, value: &str) -> Result<()> {
        let name = CString::new(name)?;
        let value = CString::new(value)?;
        let rc = unsafe {
            self.lib
                .get::<unsafe extern "C" fn(c_int, *const c_char) -> c_int>(
                    name.as_bytes_with_nul(),
                )?(self.id, value.as_ptr())
        };
        self.check(rc)
    }
    pub fn status(&self) -> Result<Value> {
        let mut out = std::ptr::null_mut();
        let rc = unsafe {
            self.lib
                .get::<unsafe extern "C" fn(c_int, *mut *mut c_char) -> c_int>(
                    b"tailscale_status_json\0",
                )?(self.id, &mut out)
        };
        self.check(rc)?;
        ensure!(!out.is_null(), "Empty Tailscale status");
        let result = unsafe {
            let bytes = CStr::from_ptr(out).to_bytes();
            let value = serde_json::from_slice(bytes);
            libc::free(out.cast());
            value
        };
        Ok(result?)
    }
    pub fn login(&self) -> Result<()> {
        self.localapi_post("login-interactive", &[], "Tailscale login could not start")
    }
    /// Starts enrollment without a browser. Completion is reported by `status()`.
    /// The caller must obtain the auth key from an explicit provisioning flow.
    pub fn login_with_auth_key(&self, auth_key: &str) -> Result<()> {
        let body = auth_key_body(auth_key)?;
        ensure!(
            self.status()?["BackendState"] == "NeedsLogin",
            "Key enrollment requires a signed-out Tailscale node"
        );
        self.localapi_post("start", &body, "Tailscale key enrollment could not start")?;
        // Like `tailscale up`, trigger the login state machine after supplying
        // Options.AuthKey. This requests enrollment; it does not open a browser.
        self.login()
    }
    /// Restore existing credentials first; use an enrollment key only if signed out.
    pub fn enroll_and_wait(
        &self,
        auth_key: Option<&str>,
        timeout: Duration,
        on_status: impl FnMut(Value),
    ) -> Result<()> {
        wait_for_enrollment(
            auth_key,
            timeout,
            || self.status(),
            |key| self.login_with_auth_key(key),
            on_status,
        )
    }
    /// Signs this laptop out of the Tailscale account so another account can be used.
    pub fn logout(&self) -> Result<()> {
        self.localapi_post("logout", &[], "Tailscale sign out failed")
    }
    fn localapi_post(&self, endpoint: &str, body: &[u8], failure: &str) -> Result<()> {
        use base64::Engine;
        let (mut addr, mut proxy, mut credential) =
            ([0 as c_char; 128], [0 as c_char; 33], [0 as c_char; 33]);
        let rc = unsafe {
            self.lib.get::<unsafe extern "C" fn(
                c_int,
                *mut c_char,
                usize,
                *mut c_char,
                *mut c_char,
            ) -> c_int>(b"tailscale_loopback\0")?(
                self.id,
                addr.as_mut_ptr(),
                addr.len(),
                proxy.as_mut_ptr(),
                credential.as_mut_ptr(),
            )
        };
        self.check(rc)?;
        let addr = unsafe { CStr::from_ptr(addr.as_ptr()) }.to_str()?;
        let credential = unsafe { CStr::from_ptr(credential.as_ptr()) }.to_str()?;
        let auth = base64::engine::general_purpose::STANDARD.encode(format!(":{credential}"));
        let mut stream = std::net::TcpStream::connect(addr)?;
        stream.set_read_timeout(Some(Duration::from_secs(5)))?;
        stream.set_write_timeout(Some(Duration::from_secs(5)))?;
        localapi_request(&mut stream, addr, &auth, endpoint, body, failure)
    }
    pub fn dial(&self, address: &str) -> Result<std::os::unix::net::UnixStream> {
        self.dial_timeout(address, Duration::from_secs(12))
    }
    pub fn dial_timeout(
        &self,
        address: &str,
        timeout: Duration,
    ) -> Result<std::os::unix::net::UnixStream> {
        let addr = CString::new(address)?;
        let mut fd = -1;
        let rc = unsafe {
            self.lib
                .get::<unsafe extern "C" fn(c_int, *const c_char, c_int, *mut c_int) -> c_int>(
                    b"RtcDialDeadline\0",
                )?(
                self.id,
                addr.as_ptr(),
                timeout.as_millis().min(30000) as c_int,
                &mut fd,
            )
        };
        self.check(rc)?;
        let stream = unsafe { std::os::unix::net::UnixStream::from_raw_fd(fd) };
        stream.set_read_timeout(Some(Duration::from_secs(15)))?;
        stream.set_write_timeout(Some(Duration::from_secs(15)))?;
        Ok(stream)
    }
    pub fn listen(&self, port: u16) -> Result<RawFd> {
        let addr = CString::new(format!(":{port}"))?;
        let mut fd = -1;
        let rc = unsafe {
            self.lib.get::<unsafe extern "C" fn(
                c_int,
                *const c_char,
                *const c_char,
                *mut c_int,
            ) -> c_int>(b"tailscale_listen\0")?(
                self.id, c"tcp".as_ptr(), addr.as_ptr(), &mut fd
            )
        };
        self.check(rc)?;
        Ok(fd)
    }
    pub fn accept(&self, listener: RawFd) -> Result<std::os::unix::net::UnixStream> {
        let mut fd = -1;
        let rc = unsafe {
            self.lib
                .get::<unsafe extern "C" fn(c_int, *mut c_int) -> c_int>(b"tailscale_accept\0")?(
                listener, &mut fd,
            )
        };
        self.check(rc)?;
        let stream = unsafe { std::os::unix::net::UnixStream::from_raw_fd(fd) };
        stream.set_read_timeout(Some(Duration::from_secs(10)))?;
        stream.set_write_timeout(Some(Duration::from_secs(10)))?;
        Ok(stream)
    }
}

fn wait_for_enrollment(
    auth_key: Option<&str>,
    timeout: Duration,
    mut status: impl FnMut() -> Result<Value>,
    mut enroll: impl FnMut(&str) -> Result<()>,
    mut on_status: impl FnMut(Value),
) -> Result<()> {
    let deadline = std::time::Instant::now() + timeout;
    let mut submitted = false;
    loop {
        let value = status()?;
        let state = value["BackendState"]
            .as_str()
            .unwrap_or("Starting")
            .to_owned();
        on_status(value);
        match state.as_str() {
            "Running" => return Ok(()),
            "NeedsMachineAuth" => bail!("Tailscale device approval is required. Approve this phone in the Tailscale admin console on your laptop, then retry."),
            "Stopped" => bail!("The phone private network is stopped. Reconnect in Settings, then scan again."),
            "NeedsLogin" if !submitted => {
                let key = auth_key.context("This legacy code needs Tailscale sign-in first; generate a phone sign-in code on the laptop")?;
                enroll(key)?;
                submitted = true;
            }
            _ => {}
        }
        let remaining = deadline.saturating_duration_since(std::time::Instant::now());
        ensure!(!remaining.is_zero(), "Phone sign-in did not complete. The code may be used or expired; generate a new code on the laptop. If this phone uses a different tailnet, sign out in Settings first.");
        std::thread::sleep(remaining.min(Duration::from_millis(250)));
    }
}

fn auth_key_body(auth_key: &str) -> Result<Vec<u8>> {
    validate_auth_key(auth_key)?;
    Ok(serde_json::to_vec(
        &serde_json::json!({"AuthKey": auth_key}),
    )?)
}

pub fn validate_auth_key(auth_key: &str) -> Result<()> {
    // Accept node auth keys only, never OAuth/API credentials or file references.
    ensure!(
        auth_key.starts_with("tskey-auth-")
            && (12..=512).contains(&auth_key.len())
            && auth_key
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-'),
        "Invalid Tailscale auth key"
    );
    Ok(())
}

fn localapi_request(
    stream: &mut (impl Read + Write),
    addr: &str,
    auth: &str,
    endpoint: &str,
    body: &[u8],
    failure: &str,
) -> Result<()> {
    write!(stream,"POST /localapi/v0/{endpoint} HTTP/1.0\r\nHost: {addr}\r\nAuthorization: Basic {auth}\r\nSec-Tailscale: localapi\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",body.len())?;
    stream.write_all(body)?;
    stream.flush()?;
    // Read only a bounded status line. Error bodies/reason phrases can echo secrets.
    let mut line = String::new();
    use std::io::BufRead;
    std::io::BufReader::new(stream.take(4096)).read_line(&mut line)?;
    let mut fields = line.split_whitespace();
    let version = fields.next();
    let code = fields.next().and_then(|v| v.parse::<u16>().ok());
    ensure!(
        matches!(version, Some("HTTP/1.0" | "HTTP/1.1"))
            && code.is_some_and(|v| (200..300).contains(&v)),
        "{failure}"
    );
    Ok(())
}

#[cfg(test)]
mod enrollment_tests {
    use super::*;

    #[test]
    fn restores_existing_identity_or_enrolls_once_without_replaying_a_key() {
        for (states, expected) in [
            (vec!["Starting", "Running"], 0),
            (vec!["NeedsLogin", "NeedsLogin", "Starting", "Running"], 1),
        ] {
            let mut states = states.into_iter();
            let mut attempts = 0;
            wait_for_enrollment(
                Some("tskey-auth-test-only"),
                Duration::from_secs(2),
                || Ok(serde_json::json!({"BackendState":states.next().unwrap()})),
                |_| {
                    attempts += 1;
                    Ok(())
                },
                |_| {},
            )
            .unwrap();
            assert_eq!(attempts, expected);
        }
        let mut attempts = 0;
        let error = wait_for_enrollment(
            Some("tskey-auth-test-only"),
            Duration::ZERO,
            || Ok(serde_json::json!({"BackendState":"NeedsLogin"})),
            |_| {
                attempts += 1;
                Ok(())
            },
            |_| {},
        )
        .unwrap_err()
        .to_string();
        assert_eq!(attempts, 1);
        assert!(!error.contains("tskey-"));
        assert!(wait_for_enrollment(
            None,
            Duration::ZERO,
            || Ok(serde_json::json!({"BackendState":"NeedsLogin"})),
            |_| panic!("legacy code cannot enroll"),
            |_| {}
        )
        .is_err());
    }

    #[test]
    fn enrollment_rejects_other_credentials_and_injection_without_echoing_input() {
        for key in [
            "",
            "tskey-auth-",
            "tskey-api-test",
            "tskey-client-test",
            "file:/secret",
            "tskey-auth-test\r\nInjected: yes",
        ] {
            let error = auth_key_body(key).unwrap_err().to_string();
            assert_eq!(error, "Invalid Tailscale auth key");
        }
    }

    #[test]
    fn enrollment_sends_auth_key_only_in_json_body() {
        let body = auth_key_body("tskey-auth-test-only").unwrap();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            use std::io::BufRead;
            let (mut socket, _) = listener.accept().unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            let mut reader = std::io::BufReader::new(&mut socket);
            let mut headers = String::new();
            loop {
                let mut line = String::new();
                assert!(reader.read_line(&mut line).unwrap() > 0);
                if line == "\r\n" {
                    break;
                }
                headers.push_str(&line);
            }
            assert!(headers.starts_with("POST /localapi/v0/start HTTP/1.0\r\n"));
            assert!(!headers.contains("tskey-auth-"));
            let length: usize = headers
                .lines()
                .find_map(|v| v.strip_prefix("Content-Length: "))
                .unwrap()
                .parse()
                .unwrap();
            let mut received = vec![0; length];
            reader.read_exact(&mut received).unwrap();
            let json: Value = serde_json::from_slice(&received).unwrap();
            assert_eq!(json["AuthKey"], "tskey-auth-test-only");
            assert_eq!(json.as_object().unwrap().len(), 1);
            socket
                .write_all(b"HTTP/1.0 204 No Content\r\n\r\n")
                .unwrap();
        });
        let mut socket = std::net::TcpStream::connect(address).unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        localapi_request(
            &mut socket,
            &address.to_string(),
            "test",
            "start",
            &body,
            "Enrollment failed",
        )
        .unwrap();
        server.join().unwrap();
    }

    #[test]
    fn enrollment_errors_do_not_expose_response_secrets() {
        struct Reply(std::io::Cursor<Vec<u8>>);
        impl Read for Reply {
            fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
                self.0.read(out)
            }
        }
        impl Write for Reply {
            fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
                Ok(bytes.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        for response in [
            "HTTP/1.0 401 tskey-auth-test-only\r\n\r\n",
            "HTTP/1.1 20 broken\r\n",
            "not-http tskey-auth-test-only\r\n",
        ] {
            let mut stream = Reply(std::io::Cursor::new(response.as_bytes().to_vec()));
            let error = localapi_request(
                &mut stream,
                "127.0.0.1",
                "test",
                "start",
                &[],
                "Enrollment failed",
            )
            .unwrap_err();
            assert_eq!(error.to_string(), "Enrollment failed");
        }
    }
}
impl Drop for TailNode {
    fn drop(&mut self) {
        unsafe {
            if let Ok(close) = self
                .lib
                .get::<unsafe extern "C" fn(c_int) -> c_int>(b"tailscale_close\0")
            {
                close(self.id);
            }
        }
    }
}
