//! How the window fetches the ACP registry and agents' downloads (spec issue 174, PR 3): over
//! HTTPS with `ureq` and Rust's own TLS, following redirects, as GitHub's release downloads need.
//! A `file://` address is read from the disk, for trying the picker on a registry of one's own.
//! Nothing is fetched until the chat opens on the picker, or with an agent from the registry,
//! whose updates it looks for.

use crabsim_chat::install::Fetch;
use std::io::{Read, Write};
use std::time::Duration;

/// Fetches over HTTPS, naming itself only as crabsim.
pub struct Https {
    agent: ureq::Agent,
}

impl Default for Https {
    fn default() -> Https {
        let config = ureq::Agent::config_builder().timeout_connect(Some(Duration::from_secs(30))).user_agent("crabsim").build();
        Https { agent: config.into() }
    }
}

impl Fetch for Https {
    fn fetch(&self, url: &str, into: &mut dyn Write, progress: &mut dyn FnMut(u64, Option<u64>) -> bool) -> Result<(), String> {
        let (mut reader, total): (Box<dyn Read>, Option<u64>) = match url.strip_prefix("file://") {
            Some(path) => {
                // `file:///C:/…` on Windows names the drive after the third slash.
                let path = if path.len() > 2 && path.starts_with('/') && path.as_bytes()[2] == b':' { &path[1..] } else { path };
                let file = std::fs::File::open(path).map_err(|error| error.to_string())?;
                let total = file.metadata().ok().map(|metadata| metadata.len());
                (Box::new(file), total)
            }
            None => {
                let response = self.agent.get(url).call().map_err(|error| error.to_string())?;
                let total = response.headers().get("content-length").and_then(|value| value.to_str().ok()).and_then(|value| value.parse().ok());
                (Box::new(response.into_body().into_reader()), total)
            }
        };
        let mut buffer = vec![0; 64 * 1024];
        let mut done = 0u64;
        loop {
            let read = reader.read(&mut buffer).map_err(|error| error.to_string())?;
            if read == 0 {
                return Ok(());
            }
            into.write_all(&buffer[..read]).map_err(|error| error.to_string())?;
            done += read as u64;
            if !progress(done, total) {
                return Err("cancelled".to_string());
            }
        }
    }
}
