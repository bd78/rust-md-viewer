//! Single-instance server and client hand-off (T6.2).

use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::net::TcpListener;
use std::path::PathBuf;

use crate::config::data_dir;

#[derive(Serialize, Deserialize)]
struct InstanceRecord {
    port: u16,
    token: String,
    pid: u32,
}

pub struct SingleInstance {
    _lock_file: File,
    _listener: TcpListener,
    _token: String,
}

impl SingleInstance {
    pub fn try_acquire(_paths: &[PathBuf]) -> Result<Option<Self>, Box<dyn std::error::Error>> {
        let d = data_dir();
        let lock_path = d.join("instance.lock");

        let lock_file = match File::create(&lock_path) {
            Ok(f) => f,
            Err(_) => return Ok(None),
        };

        let listener = TcpListener::bind("127.0.0.1:0")?;
        let port = listener.local_addr()?.port();

        let mut token_bytes = [0u8; 16];
        getrandom::getrandom(&mut token_bytes).map_err(|e| std::io::Error::other(e.to_string()))?;
        let token = hex::encode(token_bytes);

        let record = InstanceRecord {
            port,
            token: token.clone(),
            pid: std::process::id(),
        };

        let json = serde_json::to_string(&record)?;
        fs::write(d.join("instance.json"), json)?;

        Ok(Some(Self {
            _lock_file: lock_file,
            _listener: listener,
            _token: token,
        }))
    }
}
