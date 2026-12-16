use std::error::Error;
use std::fs::OpenOptions;
use std::io::{self, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::time::Duration;

use clap::Parser;
use zarlib::operations::{
    CollisionPolicy, CompressedStream, ExistingPolicy, ExtractionOptions,
    extract_archive_with_progress,
};
use zarlib::tls as streaming_tls;

#[allow(dead_code)]
mod streaming_auth;
#[allow(dead_code)]
mod streaming_protocol;

#[derive(Parser)]
pub(crate) struct Args {
    address: String,
    mode: String,
    output: PathBuf,
    #[arg(
        long,
        requires = "tls_server_name",
        help = "PEM trusted CA certificate"
    )]
    tls_ca: Option<PathBuf>,
    #[arg(
        long,
        requires = "tls_ca",
        help = "Expected TLS server DNS name or IP address"
    )]
    tls_server_name: Option<String>,
    #[command(flatten)]
    auth: streaming_auth::ClientArgs,
}

fn main() -> Result<(), Box<dyn Error>> {
    let args = Args::parse();
    if args.mode != "archive" && args.mode != "tree" {
        return Err("mode must be archive or tree".into());
    }
    let mut socket = connect(&args)?;
    receive(&mut socket, &args.mode, &args.output)
}

pub(crate) fn connect(args: &Args) -> Result<streaming_tls::Connection, Box<dyn Error>> {
    let tls = match (&args.tls_ca, &args.tls_server_name) {
        (Some(ca), Some(name)) => Some((streaming_tls::client_config(ca)?, name)),
        (None, None) => None,
        _ => return Err("TLS CA and server name must be provided together".into()),
    };
    let credentials = match (&args.auth.username, &args.auth.password_file) {
        (Some(username), Some(path)) if tls.is_some() => Some((
            username,
            streaming_auth::read_password(path).map_err(|error| error as Box<dyn Error>)?,
        )),
        (None, None) => None,
        _ => return Err("authentication requires username, password file and TLS".into()),
    };
    let socket = TcpStream::connect(&args.address)?;
    socket.set_read_timeout(Some(Duration::from_secs(60)))?;
    socket.set_write_timeout(Some(Duration::from_secs(60)))?;
    let mut socket = match tls {
        Some((config, name)) => streaming_tls::client(socket, config, name)?,
        None => streaming_tls::Connection::plain(socket),
    };
    if let Some((username, password)) = credentials {
        streaming_auth::authenticate_client(&mut socket, username, &password)
            .map_err(|error| error as Box<dyn Error>)?;
    }
    Ok(socket)
}

pub(crate) fn receive(
    socket: &mut impl Read,
    mode: &str,
    output: &Path,
) -> Result<(), Box<dyn Error>> {
    let mut size = [0; 8];
    socket.read_exact(&mut size)?;
    let mut compressed;
    let input: &mut dyn Read = if &size == streaming_protocol::MAGIC_FILE_COMPRESSED
        || &size == streaming_protocol::MAGIC_FILE_COMPRESSED_LEGACY
    {
        compressed = if &size == streaming_protocol::MAGIC_FILE_COMPRESSED {
            CompressedStream::new(socket)
        } else {
            CompressedStream::new_legacy(socket)
        };
        compressed.read_exact(&mut size)?;
        &mut compressed
    } else {
        socket
    };
    let size = u64::from_be_bytes(size);
    let mut input = input.take(size);
    match mode {
        "archive" => {
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(output)?;
            io::copy(&mut input, &mut file)?;
            file.flush()?;
        }
        "tree" => {
            let mut archive = tempfile::NamedTempFile::new()?;
            io::copy(&mut input, &mut archive)?;
            if input.limit() != 0 {
                return Err(
                    "server closed the connection before sending the complete archive".into(),
                );
            }
            archive.flush()?;
            extract_archive_with_progress(
                archive
                    .path()
                    .to_str()
                    .ok_or("invalid temporary archive path")?,
                output,
                ExtractionOptions {
                    dry_run: false,
                    to: None,
                    collision_policy: CollisionPolicy::Rename,
                    existing_policy: ExistingPolicy::Error,
                    restore_metadata: false,
                    restore_symlinks: true,
                    allow_external_link_targets: false,
                    restore_devices: false,
                    strip_top_level: false,
                },
                None,
                None,
            )?;
        }
        _ => return Err("mode must be archive or tree".into()),
    }
    if input.limit() != 0 {
        return Err("server closed the connection before sending the complete archive".into());
    }
    Ok(())
}
