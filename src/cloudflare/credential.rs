use anyhow::{Context, Result, ensure};
use std::{fs, io::Write, path::PathBuf};

fn path() -> Result<PathBuf> {
    Ok(crate::config::data_dir()?.join("cloudflare-token.dat"))
}

pub(super) fn load_token() -> Result<String> {
    let mut stored = fs::read(path()?)?;
    let bytes = protect(&mut stored, false)?;
    String::from_utf8(bytes).context("Invalid saved Cloudflare token")
}

pub fn has_token() -> bool {
    path().is_ok_and(|path| path.is_file())
}

pub fn save_token(input: &str) -> Result<()> {
    let mut token = input.trim().as_bytes().to_owned();
    ensure!(
        (20..=2048).contains(&token.len())
            && token
                .iter()
                .all(|b| b.is_ascii_alphanumeric() || b"-_+=/".contains(b)),
        "Invalid Cloudflare tunnel token"
    );
    let mut file_data = protect(&mut token, true)?;
    let target = path()?;
    let dir = target
        .parent()
        .context("Invalid Cloudflare config directory")?;
    fs::create_dir_all(dir)?;
    let mut output = tempfile::NamedTempFile::new_in(dir)?;
    output.write_all(&file_data)?;
    output.as_file().sync_all()?;
    output.persist(target)?;
    file_data.fill(0);
    Ok(())
}

#[cfg(windows)]
fn protect(input: &mut [u8], encrypt: bool) -> Result<Vec<u8>> {
    use std::ptr;
    use windows_sys::Win32::{
        Foundation::LocalFree,
        Security::Cryptography::{
            CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
        },
    };
    let length = u32::try_from(input.len())?;
    let source = CRYPT_INTEGER_BLOB {
        pbData: input.as_mut_ptr(),
        cbData: length,
    };
    let mut target = CRYPT_INTEGER_BLOB::default();
    // DPAPI allocates the output and binds protected data to this Windows user.
    unsafe {
        let ok = if encrypt {
            CryptProtectData(
                &source,
                ptr::null(),
                ptr::null(),
                ptr::null(),
                ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut target,
            )
        } else {
            CryptUnprotectData(
                &source,
                ptr::null_mut(),
                ptr::null(),
                ptr::null(),
                ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut target,
            )
        };
        input.fill(0);
        if ok == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        let buffer = std::slice::from_raw_parts_mut(target.pbData, target.cbData as usize);
        let result = buffer.to_vec();
        buffer.fill(0);
        LocalFree(target.pbData.cast());
        Ok(result)
    }
}

#[cfg(not(windows))]
fn protect(input: &mut [u8], _: bool) -> Result<Vec<u8>> {
    // NamedTempFile creates a user-only file on Unix.
    Ok(input.to_vec())
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn dpapi_decrypts_the_saved_token_for_this_windows_user() -> Result<()> {
        let original = b"synthetic-token-used-only-in-this-test";
        let mut token = original.to_vec();
        let mut encrypted = protect(&mut token, true)?;
        assert!(
            !encrypted
                .windows(original.len())
                .any(|part| part == original)
        );
        assert_eq!(protect(&mut encrypted, false)?, original);
        Ok(())
    }
}
