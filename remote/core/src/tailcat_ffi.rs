//! Dynamically loaded Tailcat C ABI. Unsafe code stays in this module.
use anyhow::{ensure, Context, Result};
use libloading::Library;
use std::{
    ffi::{CStr, CString},
    os::raw::{c_char, c_void},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
};

pub type Handle = u64;
pub type Token = u64;

pub const TC_NO_CANCEL: Token = 0;
pub const TC_OK: i32 = 0;
pub const TC_INVALID_ARGUMENT: i32 = 1;
pub const TC_CLOSED: i32 = 2;
pub const TC_TIMEOUT: i32 = 3;
pub const TC_CANCELLED: i32 = 4;
pub const TC_FAILURE: i32 = 5;
pub const TC_EOF: i32 = 6;
pub const TC_TCP: i32 = 1;
pub const TC_UDP: i32 = 2;

#[derive(Debug)]
pub struct TailcatError {
    pub status: i32,
    message: String,
}
impl std::fmt::Display for TailcatError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Tailcat status {}: {}", self.status, self.message)
    }
}
impl std::error::Error for TailcatError {}

/// Refuse to load a native library that other users could have replaced.
pub fn verify_library(path: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let meta = std::fs::metadata(path).context("Embedded Tailcat library is missing")?;
    ensure!(meta.is_file(), "Embedded Tailcat library is not a file");
    ensure!(
        meta.permissions().mode() & 0o022 == 0,
        "Embedded Tailcat library must not be group or world writable"
    );
    Ok(())
}

type AbiVersion = unsafe extern "C" fn() -> u32;
type BuildInfo = unsafe extern "C" fn(*mut *mut c_char, *mut *mut c_char) -> i32;
type TokenNew = unsafe extern "C" fn(i64, *mut Token, *mut *mut c_char) -> i32;
type TokenCancel = unsafe extern "C" fn(Token, *mut *mut c_char) -> i32;
type Close = unsafe extern "C" fn(Handle, *mut *mut c_char) -> i32;
type Free = unsafe extern "C" fn(*mut c_void);
type NewResource = unsafe extern "C" fn(*mut c_char, *mut Handle, *mut *mut c_char) -> i32;
type ClientDial =
    unsafe extern "C" fn(Handle, Token, u16, i32, *mut Handle, *mut *mut c_char) -> i32;
type ServerStart = unsafe extern "C" fn(Handle, Token, *mut *mut c_char) -> i32;
type ServerListen =
    unsafe extern "C" fn(Handle, Token, u16, i32, *mut Handle, *mut *mut c_char) -> i32;
type ListenerAccept =
    unsafe extern "C" fn(Handle, Token, *mut Handle, *mut *mut c_char) -> i32;
type ConnRead = unsafe extern "C" fn(
    Handle, Token, *mut c_void, usize, *mut usize, *mut *mut c_char,
) -> i32;
type ConnWrite = unsafe extern "C" fn(
    Handle, Token, *mut c_void, usize, *mut usize, *mut *mut c_char,
) -> i32;
type ConnCloseWrite = unsafe extern "C" fn(Handle, Token, *mut *mut c_char) -> i32;
type ConnReadable = unsafe extern "C" fn(Handle, *mut i32, *mut *mut c_char) -> i32;
type Info = unsafe extern "C" fn(Handle, Token, *mut *mut c_char, *mut *mut c_char) -> i32;
type ClientPing = unsafe extern "C" fn(Handle, Token, *mut i32, *mut *mut c_char) -> i32;
type ClientDiscoPing =
    unsafe extern "C" fn(Handle, Token, *mut *mut c_char, *mut *mut c_char) -> i32;
type ServerKey = unsafe extern "C" fn(Handle, Token, *mut c_char, *mut *mut c_char) -> i32;
type ServerDisconnect =
    unsafe extern "C" fn(Handle, Token, *mut c_char, *mut i32, *mut *mut c_char) -> i32;
type Drain = unsafe extern "C" fn(Handle, Token, *mut *mut c_char) -> i32;
type AddressParse =
    unsafe extern "C" fn(*mut c_char, *mut *mut c_char, *mut *mut c_char) -> i32;
type AddressResolve = unsafe extern "C" fn(
    Token, *mut c_char, *mut c_char, *mut *mut c_char, *mut *mut c_char,
) -> i32;
type KeyGenerate = unsafe extern "C" fn(*mut *mut c_char, *mut *mut c_char) -> i32;
type ConnPeerKey =
    unsafe extern "C" fn(Handle, Token, *mut *mut c_char, *mut *mut c_char) -> i32;

pub struct LoadedLibrary {
    _library: Library,
    abi_version: AbiVersion,
    build_info: BuildInfo,
    token_new: TokenNew,
    token_cancel: TokenCancel,
    close: Close,
    free: Free,
    client_new: NewResource,
    server_new: NewResource,
    client_dial: ClientDial,
    server_start: ServerStart,
    server_listen: ServerListen,
    listener_accept: ListenerAccept,
    conn_read: ConnRead,
    conn_write: ConnWrite,
    conn_close_write: ConnCloseWrite,
    conn_readable: ConnReadable,
    info: Info,
    client_ping: ClientPing,
    client_disco_ping: ClientDiscoPing,
    server_allow_client: ServerKey,
    server_remove_client: ServerKey,
    server_disconnect_client: ServerDisconnect,
    drain: Drain,
    address_parse: AddressParse,
    address_resolve: AddressResolve,
    key_generate: KeyGenerate,
    conn_peer_key: ConnPeerKey,
}

static PROCESS_LIBRARY: OnceLock<Mutex<Option<(PathBuf, Arc<LoadedLibrary>)>>> =
    OnceLock::new();

impl LoadedLibrary {
    pub fn load(path: &Path) -> Result<Arc<Self>> {
        verify_library(path)?;
        let canonical = path.canonicalize().context("Cannot resolve Tailcat library path")?;
        let slot = PROCESS_LIBRARY.get_or_init(|| Mutex::new(None));
        let mut guard = slot.lock().unwrap_or_else(std::sync::PoisonError::into_inner);

        if let Some((loaded_path, loaded)) = guard.as_ref() {
            ensure!(
                loaded_path == &canonical,
                "A different Tailcat library is already loaded in this process"
            );
            return Ok(loaded.clone());
        }

        // Go's shared runtime must remain mapped until process exit.
        let os_library = unsafe {
            libloading::os::unix::Library::open(
                Some(&canonical),
                libc::RTLD_NOW | libc::RTLD_NODELETE,
            )
        }
        .context("Embedded Tailcat library is missing")?;
        let library = Library::from(os_library);

        macro_rules! symbol {
            ($name:literal, $ty:ty) => {
                unsafe { *library.get::<$ty>(concat!($name, "\0").as_bytes())? }
            };
        }

        let loaded = Arc::new(Self {
            abi_version: symbol!("tc_abi_version", AbiVersion),
            build_info: symbol!("tc_build_info", BuildInfo),
            token_new: symbol!("tc_token_new", TokenNew),
            token_cancel: symbol!("tc_token_cancel", TokenCancel),
            close: symbol!("tc_close", Close),
            free: symbol!("tc_free", Free),
            client_new: symbol!("tc_client_new", NewResource),
            server_new: symbol!("tc_server_new", NewResource),
            client_dial: symbol!("tc_client_dial", ClientDial),
            server_start: symbol!("tc_server_start", ServerStart),
            server_listen: symbol!("tc_server_listen", ServerListen),
            listener_accept: symbol!("tc_listener_accept", ListenerAccept),
            conn_read: symbol!("tc_conn_read", ConnRead),
            conn_write: symbol!("tc_conn_write", ConnWrite),
            conn_close_write: symbol!("tc_conn_close_write", ConnCloseWrite),
            conn_readable: symbol!("tc_conn_readable", ConnReadable),
            info: symbol!("tc_info", Info),
            client_ping: symbol!("tc_client_ping", ClientPing),
            client_disco_ping: symbol!("tc_client_disco_ping", ClientDiscoPing),
            server_allow_client: symbol!("tc_server_allow_client", ServerKey),
            server_remove_client: symbol!("tc_server_remove_client", ServerKey),
            server_disconnect_client: symbol!("tc_server_disconnect_client", ServerDisconnect),
            drain: symbol!("tc_drain", Drain),
            address_parse: symbol!("tc_address_parse", AddressParse),
            address_resolve: symbol!("tc_address_resolve", AddressResolve),
            key_generate: symbol!("tc_key_generate", KeyGenerate),
            conn_peer_key: symbol!("tc_conn_peer_key", ConnPeerKey),
            _library: library,
        });

        let abi = unsafe { (loaded.abi_version)() };
        ensure!(abi == 1, "Unsupported Tailcat C ABI version");
        *guard = Some((canonical, loaded.clone()));
        Ok(loaded)
    }

    fn input(value: &str) -> Result<CString> {
        CString::new(value).context("Tailcat input contains a NUL byte")
    }

    fn take_string(&self, ptr: *mut c_char) -> Option<String> {
        if ptr.is_null() {
            return None;
        }
        // The C API transfers this allocation to the caller.
        unsafe {
            let value = CStr::from_ptr(ptr).to_string_lossy().into_owned();
            (self.free)(ptr.cast());
            Some(value)
        }
    }

    fn status(&self, status: i32, error: *mut c_char) -> Result<()> {
        let message = self.take_string(error);
        if status == TC_OK {
            return Ok(());
        }
        Err(anyhow::Error::new(TailcatError {
            status,
            message: message.unwrap_or_else(|| "No error message supplied".into()),
        }))
    }

    fn text_result(
        &self,
        status: i32,
        out: *mut c_char,
        error: *mut c_char,
    ) -> Result<String> {
        let value = self.take_string(out);
        let message = self.take_string(error);
        if status != TC_OK {
            return Err(anyhow::Error::new(TailcatError {
                status,
                message: message.unwrap_or_else(|| "No error message supplied".into()),
            }));
        }
        value.context("Tailcat returned an empty string")
    }

    fn handle_result(
        &self,
        status: i32,
        out: Handle,
        error: *mut c_char,
    ) -> Result<Handle> {
        let message = self.take_string(error);
        if status != TC_OK {
            return Err(anyhow::Error::new(TailcatError {
                status,
                message: message.unwrap_or_else(|| "No error message supplied".into()),
            }));
        }
        ensure!(out != 0, "Tailcat returned an empty handle");
        Ok(out)
    }

    pub fn build_info(&self) -> Result<String> {
        let mut out = std::ptr::null_mut();
        let mut error = std::ptr::null_mut();
        let status = unsafe { (self.build_info)(&mut out, &mut error) };
        self.text_result(status, out, error)
    }

    pub fn token_new(&self, timeout_ns: i64) -> Result<Token> {
        let mut out = 0;
        let mut error = std::ptr::null_mut();
        let status = unsafe { (self.token_new)(timeout_ns, &mut out, &mut error) };
        self.handle_result(status, out, error)
    }

    pub fn token_cancel(&self, token: Token) -> Result<()> {
        let mut error = std::ptr::null_mut();
        let status = unsafe { (self.token_cancel)(token, &mut error) };
        self.status(status, error)
    }

    pub fn close(&self, handle: Handle) -> Result<()> {
        if handle == TC_NO_CANCEL {
            return Ok(());
        }
        let mut error = std::ptr::null_mut();
        let status = unsafe { (self.close)(handle, &mut error) };
        self.status(status, error)
    }

    pub fn client_new(&self, config: &str) -> Result<Handle> {
        self.new_resource(self.client_new, config)
    }
    pub fn server_new(&self, config: &str) -> Result<Handle> {
        self.new_resource(self.server_new, config)
    }
    fn new_resource(&self, call: NewResource, config: &str) -> Result<Handle> {
        let config = Self::input(config)?;
        let mut out = 0;
        let mut error = std::ptr::null_mut();
        let status = unsafe { call(config.as_ptr() as *mut c_char, &mut out, &mut error) };
        self.handle_result(status, out, error)
    }

    pub fn server_start(&self, server: Handle, token: Token) -> Result<()> {
        let mut error = std::ptr::null_mut();
        let status = unsafe { (self.server_start)(server, token, &mut error) };
        self.status(status, error)
    }

    pub fn server_listen(&self, server: Handle, token: Token, port: u16) -> Result<Handle> {
        let mut out = 0;
        let mut error = std::ptr::null_mut();
        let status = unsafe {
            (self.server_listen)(server, token, port, TC_TCP, &mut out, &mut error)
        };
        self.handle_result(status, out, error)
    }

    pub fn listener_accept(&self, listener: Handle, token: Token) -> Result<Handle> {
        let mut out = 0;
        let mut error = std::ptr::null_mut();
        let status = unsafe { (self.listener_accept)(listener, token, &mut out, &mut error) };
        self.handle_result(status, out, error)
    }

    pub fn client_dial(&self, client: Handle, token: Token, port: u16) -> Result<Handle> {
        let mut out = 0;
        let mut error = std::ptr::null_mut();
        let status = unsafe {
            (self.client_dial)(client, token, port, TC_TCP, &mut out, &mut error)
        };
        self.handle_result(status, out, error)
    }

    pub fn conn_read(&self, conn: Handle, token: Token, buf: &mut [u8]) -> Result<usize> {
        let mut count = 0;
        let mut error = std::ptr::null_mut();
        let status = unsafe {
            (self.conn_read)(
                conn,
                token,
                buf.as_mut_ptr().cast(),
                buf.len(),
                &mut count,
                &mut error,
            )
        };
        let message = self.take_string(error);
        if count > 0 {
            return Ok(count);
        }
        if status == TC_EOF {
            return Ok(0);
        }
        if status != TC_OK {
            return Err(anyhow::Error::new(TailcatError {
                status,
                message: message.unwrap_or_else(|| "No error message supplied".into()),
            }));
        }
        Ok(count)
    }

    pub fn conn_write(&self, conn: Handle, token: Token, buf: &[u8]) -> Result<usize> {
        let mut count = 0;
        let mut error = std::ptr::null_mut();
        let status = unsafe {
            (self.conn_write)(
                conn,
                token,
                buf.as_ptr() as *mut c_void,
                buf.len(),
                &mut count,
                &mut error,
            )
        };
        let message = self.take_string(error);
        if count > 0 {
            return Ok(count);
        }
        if status != TC_OK {
            return Err(anyhow::Error::new(TailcatError {
                status,
                message: message.unwrap_or_else(|| "No error message supplied".into()),
            }));
        }
        Ok(count)
    }

    pub fn conn_close_write(&self, conn: Handle, token: Token) -> Result<()> {
        let mut error = std::ptr::null_mut();
        let status = unsafe { (self.conn_close_write)(conn, token, &mut error) };
        self.status(status, error)
    }

    pub fn conn_readable(&self, conn: Handle) -> Result<bool> {
        let mut out = 0;
        let mut error = std::ptr::null_mut();
        let status = unsafe { (self.conn_readable)(conn, &mut out, &mut error) };
        self.status(status, error)?;
        Ok(out != 0)
    }

    pub fn info(&self, handle: Handle, token: Token) -> Result<String> {
        let mut out = std::ptr::null_mut();
        let mut error = std::ptr::null_mut();
        let status = unsafe { (self.info)(handle, token, &mut out, &mut error) };
        self.text_result(status, out, error)
    }

    pub fn client_ping(&self, client: Handle, token: Token) -> Result<i32> {
        let mut out = 0;
        let mut error = std::ptr::null_mut();
        let status = unsafe { (self.client_ping)(client, token, &mut out, &mut error) };
        self.status(status, error)?;
        Ok(out)
    }

    pub fn client_disco_ping(&self, client: Handle, token: Token) -> Result<String> {
        let mut out = std::ptr::null_mut();
        let mut error = std::ptr::null_mut();
        let status =
            unsafe { (self.client_disco_ping)(client, token, &mut out, &mut error) };
        self.text_result(status, out, error)
    }

    pub fn allow_client(&self, server: Handle, token: Token, key: &str) -> Result<()> {
        self.server_key(self.server_allow_client, server, token, key)
    }
    pub fn remove_client(&self, server: Handle, token: Token, key: &str) -> Result<()> {
        self.server_key(self.server_remove_client, server, token, key)
    }
    fn server_key(
        &self,
        call: ServerKey,
        server: Handle,
        token: Token,
        key: &str,
    ) -> Result<()> {
        let key = Self::input(key)?;
        let mut error = std::ptr::null_mut();
        let status =
            unsafe { call(server, token, key.as_ptr() as *mut c_char, &mut error) };
        self.status(status, error)
    }

    pub fn disconnect_client(&self, server: Handle, token: Token, key: &str) -> Result<bool> {
        let key = Self::input(key)?;
        let mut out = 0;
        let mut error = std::ptr::null_mut();
        let status = unsafe {
            (self.server_disconnect_client)(
                server,
                token,
                key.as_ptr() as *mut c_char,
                &mut out,
                &mut error,
            )
        };
        self.status(status, error)?;
        Ok(out != 0)
    }

    pub fn conn_peer_key(&self, conn: Handle) -> Result<Option<String>> {
        let mut out = std::ptr::null_mut();
        let mut error = std::ptr::null_mut();
        let status = unsafe { (self.conn_peer_key)(conn, TC_NO_CANCEL, &mut out, &mut error) };
        if status == TC_INVALID_ARGUMENT {
            let _ = self.take_string(out);
            let _ = self.take_string(error);
            return Ok(None);
        }
        self.text_result(status, out, error).map(Some)
    }

    pub fn drain(&self, handle: Handle, token: Token) -> Result<()> {
        let mut error = std::ptr::null_mut();
        let status = unsafe { (self.drain)(handle, token, &mut error) };
        self.status(status, error)
    }

    pub fn address_parse(&self, address: &str) -> Result<String> {
        let address = Self::input(address)?;
        let mut out = std::ptr::null_mut();
        let mut error = std::ptr::null_mut();
        let status = unsafe {
            (self.address_parse)(address.as_ptr() as *mut c_char, &mut out, &mut error)
        };
        self.text_result(status, out, error)
    }

    pub fn address_resolve(
        &self,
        token: Token,
        address: &str,
        derp_map_url: Option<&str>,
    ) -> Result<String> {
        let address = Self::input(address)?;
        let map = derp_map_url.map(Self::input).transpose()?;
        let map_ptr = map
            .as_ref()
            .map_or(std::ptr::null_mut(), |s| s.as_ptr() as *mut c_char);
        let mut out = std::ptr::null_mut();
        let mut error = std::ptr::null_mut();
        let status = unsafe {
            (self.address_resolve)(
                token,
                address.as_ptr() as *mut c_char,
                map_ptr,
                &mut out,
                &mut error,
            )
        };
        self.text_result(status, out, error)
    }

    pub fn key_generate(&self) -> Result<String> {
        let mut out = std::ptr::null_mut();
        let mut error = std::ptr::null_mut();
        let status = unsafe { (self.key_generate)(&mut out, &mut error) };
        self.text_result(status, out, error)
    }
}
