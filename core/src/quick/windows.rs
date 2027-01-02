//! Protect the current user's discovery directory and the newly-created
//! empty temporary file before writing any offers.
use anyhow::{Result, ensure};
use std::{os::windows::ffi::OsStrExt, path::Path, ptr::null_mut};
use windows_sys::Win32::{
    Foundation::{CloseHandle, LocalFree},
    Security::{
        Authorization::{
            ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
        },
        DACL_SECURITY_INFORMATION, GetTokenInformation, PROTECTED_DACL_SECURITY_INFORMATION,
        SetFileSecurityW, TOKEN_QUERY, TOKEN_USER, TokenUser,
    },
    System::Threading::{GetCurrentProcess, OpenProcessToken},
};

fn current_sid() -> Result<String> {
    // TOKEN_USER holds an SID with at most 15 subauthorities. Keep the backing
    // storage aligned and alive until ConvertSidToStringSidW has copied it.
    let mut data = [0usize; 64];
    let mut token = null_mut();
    let mut size = 0;
    let mut ptr = null_mut();
    unsafe {
        ensure!(
            OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) != 0,
            "user token"
        );
        let ok = GetTokenInformation(
            token,
            TokenUser,
            data.as_mut_ptr().cast(),
            std::mem::size_of_val(&data) as u32,
            &mut size,
        );
        CloseHandle(token);
        ensure!(
            ok != 0 && size as usize >= std::mem::size_of::<TOKEN_USER>(),
            "user SID"
        );
        let user = &*data.as_ptr().cast::<TOKEN_USER>();
        ensure!(
            ConvertSidToStringSidW(user.User.Sid, &mut ptr) != 0,
            "user SID"
        );
        let mut n = 0;
        while *ptr.add(n) != 0 {
            n += 1;
        }
        let name = String::from_utf16(std::slice::from_raw_parts(ptr, n));
        LocalFree(ptr.cast());
        Ok(name?)
    }
}

pub(super) fn restrict(path: &Path, directory: bool) -> Result<()> {
    let flags = if directory { "OICI" } else { "" };
    let sddl: Vec<_> = format!("D:P(A;{flags};FA;;;{})", current_sid()?)
        .encode_utf16()
        .chain([0])
        .collect();
    let name: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
    let mut descriptor = null_mut();
    // The Windows APIs take NUL-terminated UTF-16 and allocate the descriptor
    // with LocalAlloc. Free it even if setting the protected DACL fails.
    unsafe {
        ensure!(
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                1,
                &mut descriptor,
                null_mut()
            ) != 0,
            "DACL"
        );
        let ok = SetFileSecurityW(
            name.as_ptr(),
            DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
            descriptor,
        );
        LocalFree(descriptor);
        ensure!(ok != 0, "DACL");
    }
    Ok(())
}
