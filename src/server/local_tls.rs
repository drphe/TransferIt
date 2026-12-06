use anyhow::Result;
use rcgen::{CertificateParams, KeyPair};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};
use time::{Duration, OffsetDateTime};

pub(super) fn paths(lan: bool, hostname: Option<&str>) -> Result<(PathBuf, PathBuf)> {
    let mut names = vec![
        "localhost".to_owned(),
        "127.0.0.1".to_owned(),
        "::1".to_owned(),
    ];
    if lan {
        if let Some(ip) = super::local_ip() {
            names.push(ip.to_string());
        }
    }
    if let Some(hostname) = hostname {
        names.push(hostname.to_owned());
    }
    // Keep the identity stable for each address set, including across app restarts.
    let cache_key = names.join("_").replace(':', "-");
    let cache = crate::config::data_dir()?.join("local-https");
    identity(&cache, &cache_key, CertificateParams::new(names)?)
}

pub(crate) fn identity(
    cache: &Path,
    cache_key: &str,
    mut params: CertificateParams,
) -> Result<(PathBuf, PathBuf)> {
    let directory = cache.join(cache_key);
    let cert = directory.join("cert.pem");
    let key = directory.join("key.pem");
    if cert.is_file() && key.is_file() {
        return Ok((cert, key));
    }

    fs::create_dir_all(cache)?;
    let staging = tempfile::tempdir_in(cache)?;
    let now = OffsetDateTime::now_utc();
    params.not_before = now - Duration::days(1);
    params.not_after = now + Duration::days(365 * 50);
    let private_key = KeyPair::generate()?;
    let certificate = params.self_signed(&private_key)?;
    for (name, pem) in [
        ("cert.pem", certificate.pem()),
        ("key.pem", private_key.serialize_pem()),
    ] {
        let mut file = tempfile::NamedTempFile::new_in(staging.path())?;
        file.write_all(pem.as_bytes())?;
        file.as_file().sync_all()?;
        file.persist(staging.path().join(name))?;
    }
    // Remove a prior incomplete pair and publish both PEM files in one rename.
    match fs::remove_dir(&directory) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) if error.kind() == std::io::ErrorKind::DirectoryNotEmpty => {
            if cert.is_file() && key.is_file() {
                return Ok((cert, key));
            }
            return Err(error.into());
        }
        Err(error) => return Err(error.into()),
    }
    if let Err(error) = fs::rename(staging.path(), &directory) {
        if !(cert.is_file() && key.is_file()) {
            return Err(error.into());
        }
    }
    Ok((cert, key))
}
