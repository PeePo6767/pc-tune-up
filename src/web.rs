//! A small web client on top of WinHTTP, which is part of Windows. Errors are WinHTTP error codes.

use std::ffi::c_void;
use std::marker::PhantomData;

use windows::Win32::Foundation::GetLastError;
use windows::Win32::Networking::WinHttp::*;
use windows::core::{HSTRING, PCWSTR};

/// How to reach a site.
pub enum Way<'a> {
    /// The way Windows is set up, like a browser does it.
    Windows,
    Proxy(&'a str),
    Direct,
}

struct Handle(*mut c_void);

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: opened by WinHTTP and closed only here.
        unsafe { let _ = WinHttpCloseHandle(self.0); }
    }
}

impl Handle {
    fn new(handle: *mut c_void) -> Result<Self, u32> {
        // SAFETY: reads this thread's last error.
        if handle.is_null() { Err(unsafe { GetLastError() }.0) } else { Ok(Self(handle)) }
    }
}

fn failed(error: windows::core::Error) -> u32 {
    error.code().0 as u32 & 0xFFFF
}

/// Its connection stays open from one request to the next.
pub struct Site {
    // In this order, because the session has to be closed last.
    connection: Handle,
    _session: Handle,
    secure: bool,
}

/// A request that has been sent, except for its body.
pub struct Request<'a> {
    handle: Handle,
    _site: PhantomData<&'a Site>,
}

impl Site {
    pub fn open(way: Way, host: &str, port: u16, secure: bool, timeout_ms: i32) -> Result<Self, u32> {
        let (access, proxy) = match way {
            Way::Windows => (WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, None),
            Way::Proxy(address) => (WINHTTP_ACCESS_TYPE_NAMED_PROXY, Some(HSTRING::from(address))),
            Way::Direct => (WINHTTP_ACCESS_TYPE_NO_PROXY, None),
        };
        let proxy = proxy.as_ref().map_or(PCWSTR::null(), |p| PCWSTR(p.as_ptr()));
        // SAFETY: the strings outlive the calls.
        unsafe {
            let session = Handle::new(WinHttpOpen(PCWSTR::null(), access, proxy, PCWSTR::null(), 0))?;
            WinHttpSetTimeouts(session.0, timeout_ms, timeout_ms, timeout_ms, timeout_ms).map_err(failed)?;
            let connection = Handle::new(WinHttpConnect(session.0, &HSTRING::from(host), port, 0))?;
            Ok(Self { connection, _session: session, secure })
        }
    }

    /// Sends a request. A body of `body` bytes has to follow with `write`.
    pub fn send(&self, verb: &str, path: &str, body: u32) -> Result<Request<'_>, u32> {
        let flags = if self.secure { WINHTTP_FLAG_SECURE } else { WINHTTP_OPEN_REQUEST_FLAGS(0) };
        // SAFETY: the strings outlive the calls, and the connection outlives the request.
        unsafe {
            let (verb, path) = (HSTRING::from(verb), HSTRING::from(path));
            let handle = Handle::new(WinHttpOpenRequest(self.connection.0, &verb, &path, PCWSTR::null(), PCWSTR::null(), std::ptr::null(), flags))?;
            WinHttpSendRequest(handle.0, None, None, 0, body, 0).map_err(failed)?;
            Ok(Request { handle, _site: PhantomData })
        }
    }
}

impl Request<'_> {
    /// Returns how much of it was taken.
    pub fn write(&self, data: &[u8]) -> Result<usize, u32> {
        let mut written = 0;
        // SAFETY: the buffer is as long as it says.
        unsafe { WinHttpWriteData(self.handle.0, Some(data.as_ptr().cast()), data.len() as u32, &mut written) }.map_err(failed)?;
        Ok(written as usize)
    }

    /// Waits for the answer, and returns its status, such as 200.
    pub fn answer(&self) -> Result<u32, u32> {
        let (mut status, mut size) = (0u32, 4u32);
        // SAFETY: `status` is as long as `size` says.
        unsafe {
            WinHttpReceiveResponse(self.handle.0, std::ptr::null_mut()).map_err(failed)?;
            WinHttpQueryHeaders(
                self.handle.0, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, PCWSTR::null(),
                Some((&raw mut status).cast()), &mut size, std::ptr::null_mut(),
            ).map_err(failed)?;
        }
        Ok(status)
    }

    /// Reads the next part of the page. 0 at its end.
    pub fn read(&self, buffer: &mut [u8]) -> Result<usize, u32> {
        let mut read = 0;
        // SAFETY: the buffer is as long as it says.
        unsafe { WinHttpReadData(self.handle.0, buffer.as_mut_ptr().cast(), buffer.len() as u32, &mut read) }.map_err(failed)?;
        Ok(read as usize)
    }
}
