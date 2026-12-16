//! zcopy: fast compressed (optionally encrypted) file-tree copy over the network.

mod client;
mod config;
mod net;
mod scan;
mod server;

use std::path::PathBuf;
use std::process::ExitCode;

use clap::Parser;
#[cfg(feature = "mimalloc")]
#[global_allocator]
static GLOBAL_ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

use config::Settings;

#[derive(Parser)]
#[command(name = "zcopy", version, author, about)]
struct Args {
    /// Run as server and store received files in this folder (created if missing)
    #[arg(
        short = 's',
        long = "server",
        value_name = "FOLDER",
        conflicts_with = "client"
    )]
    server: Option<PathBuf>,

    /// Run as client and push to this server (HOST or HOST:PORT)
    #[arg(short = 'c', long = "client", value_name = "HOST")]
    client: Option<String>,

    /// Save the sent tree as a packed .zar file on the server
    #[arg(long, requires = "client", conflicts_with = "unpack")]
    pack: bool,

    /// Extract the sent tree into files on the server (the default)
    #[arg(long, requires = "client", conflicts_with = "pack")]
    unpack: bool,

    /// Folder to send (client only)
    #[arg(value_name = "SOURCE", default_value = ".")]
    source: PathBuf,

    /// Password for authentication and encryption (or ZCOPY_PASSWORD)
    #[arg(short = 'p', long)]
    password: Option<String>,

    /// Server TLS certificate chain in PEM format
    #[arg(long, value_name = "FILE")]
    tls_cert: Option<PathBuf>,

    /// Server TLS private key in PEM format
    #[arg(long, value_name = "FILE")]
    tls_key: Option<PathBuf>,

    /// Client trust store in PEM format
    #[arg(long, value_name = "FILE")]
    tls_ca: Option<PathBuf>,

    /// Expected server certificate DNS name or IP address
    #[arg(long)]
    tls_server_name: Option<String>,

    /// Server user database containing username:Argon2id records
    #[arg(long, value_name = "FILE")]
    users: Option<PathBuf>,

    /// Client authentication username
    #[arg(long)]
    username: Option<String>,

    /// File containing the client authentication password
    #[arg(long, value_name = "FILE")]
    password_file: Option<PathBuf>,

    /// Content encryption: aes-256-gcm or chacha20-poly1305
    #[arg(long)]
    aead: Option<String>,

    /// zstd compression level
    #[arg(short = 'l', long)]
    level: Option<i32>,

    /// Comma-separated machine names or IPs allowed to connect (server)
    #[arg(long, value_delimiter = ',')]
    allow: Option<Vec<String>>,

    /// TCP port
    #[arg(long)]
    port: Option<u16>,

    /// Address to listen on (server, default 0.0.0.0)
    #[arg(long)]
    bind: Option<String>,

    /// Approximate batch size in MiB (client, default 512)
    #[arg(long)]
    batch_mib: Option<u64>,

    /// Also transfer permissions and ownership (the server must enable it too)
    #[arg(long)]
    metadata: bool,

    /// Continue without asking when other clients are connected (client)
    #[arg(short = 'y', long)]
    yes: bool,

    /// Do not show a progress bar (client)
    #[arg(long)]
    no_progress: bool,

    /// Settings file, loaded if present (default zcopy.json)
    #[arg(long, value_name = "FILE")]
    config: Option<PathBuf>,

    /// Directory for temporary archives (client)
    #[arg(long, value_name = "DIR")]
    temp: Option<PathBuf>,
}

fn run() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let args = Args::parse();
    let file = Settings::load(
        args.config.as_deref().unwrap_or("zcopy.json".as_ref()),
        args.config.is_some(),
    )?;
    let settings = Settings {
        password: args
            .password
            .or_else(|| std::env::var("ZCOPY_PASSWORD").ok()),
        tls_cert: args.tls_cert,
        tls_key: args.tls_key,
        tls_ca: args.tls_ca,
        tls_server_name: args.tls_server_name,
        users: args.users,
        username: args.username,
        password_file: args.password_file,
        aead: args.aead,
        level: args.level,
        allow: args.allow,
        port: args.port,
        bind: args.bind,
        batch_mib: args.batch_mib,
        metadata: args.metadata.then_some(true),
    }
    .or(file);

    match (args.server, args.client) {
        (Some(folder), None) => {
            if settings.password.is_none() && settings.allow.is_none() && settings.users.is_none() {
                eprintln!("zcopy: warning: no password and no allow list; anyone can write here");
            }
            let server = server::Server::bind(&folder, settings)?;
            println!(
                "zcopy: serving {} ({} entries cached) on {}",
                folder.display(),
                server.cached_entries(),
                server.local_addr()
            );
            server.serve()
        }
        (None, Some(host)) => {
            let started = std::time::Instant::now();
            let ui = client::Ui {
                progress: !args.no_progress,
                confirm: &|others| client::ask_continue(others, args.yes),
            };
            let stats = client::run(
                &host,
                &args.source,
                &settings,
                args.temp.as_deref(),
                args.pack && !args.unpack,
                &ui,
            )?;
            println!(
                "zcopy: sent {} file(s), {} byte(s) -> {} byte(s) on the wire, {} up to date, {:.1}s",
                stats.files,
                stats.source_bytes,
                stats.sent_bytes,
                stats.skipped,
                started.elapsed().as_secs_f64()
            );
            Ok(())
        }
        _ => Err("specify either -s <FOLDER> or -c <HOST>".into()),
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("zcopy: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Args;
    use clap::Parser;
    use std::fs;
    use std::path::Path;
    use std::time::{Duration, SystemTime};

    use crate::{client, config::Settings, net::*, scan, server::Server};

    static CWD_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn pack_and_unpack_flags_are_client_only_and_mutually_exclusive() {
        assert!(Args::try_parse_from(["zcopy", "--client", "host", "--pack"]).is_ok());
        assert!(Args::try_parse_from(["zcopy", "--client", "host", "--unpack"]).is_ok());
        assert!(Args::try_parse_from(["zcopy", "--pack"]).is_err());
        assert!(Args::try_parse_from(["zcopy", "--client", "host", "--pack", "--unpack"]).is_err());
    }

    fn start(root: &Path, password: Option<&str>, allow: Option<Vec<String>>) -> String {
        let server = Server::bind(
            root,
            Settings {
                password: password.map(str::to_owned),
                allow,
                port: Some(0),
                bind: Some("127.0.0.1".into()),
                ..Settings::default()
            },
        )
        .unwrap();
        let address = server.local_addr().to_string();
        std::thread::spawn(move || {
            let _ = server.serve();
        });
        address
    }

    fn run_client(
        address: &str,
        src: &Path,
        settings: &Settings,
        confirm: &dyn Fn(u32) -> bool,
    ) -> Result<client::Stats, Box<dyn std::error::Error + Send + Sync>> {
        run_client_with_mode(address, src, settings, false, confirm)
    }

    fn run_client_with_mode(
        address: &str,
        src: &Path,
        settings: &Settings,
        pack: bool,
        confirm: &dyn Fn(u32) -> bool,
    ) -> Result<client::Stats, Box<dyn std::error::Error + Send + Sync>> {
        let ui = client::Ui {
            progress: false,
            confirm,
        };
        client::run(address, src, settings, None, pack, &ui)
    }

    fn client_settings(password: Option<&str>) -> Settings {
        Settings {
            password: password.map(str::to_owned),
            ..Settings::default()
        }
    }

    #[test]
    fn authenticated_tls_transfers_and_limits_users() {
        let _cwd_test = CWD_TEST_LOCK.lock().unwrap();
        let base = tempfile::tempdir().unwrap();
        let source = base.path().join("source");
        let destination = base.path().join("destination");
        fs::create_dir_all(&source).unwrap();
        let mut first = vec![0_u8; 1 << 20];
        let mut second = vec![0_u8; 1 << 20];
        getrandom::fill(&mut first).unwrap();
        getrandom::fill(&mut second).unwrap();
        fs::write(source.join("first"), &first).unwrap();
        fs::write(source.join("second"), &second).unwrap();
        let cert = rcgen::generate_simple_self_signed(vec!["localhost".to_owned()]).unwrap();
        let cert_path = base.path().join("cert.pem");
        let key_path = base.path().join("key.pem");
        let users_path = base.path().join("users.txt");
        let password_path = base.path().join("password");
        fs::write(&cert_path, cert.cert.pem()).unwrap();
        fs::write(&key_path, cert.signing_key.serialize_pem()).unwrap();
        let hash = zarlib::auth::hash_password(b"correct").unwrap();
        fs::write(&users_path, format!("alice:{hash}\nbob:{hash}\n")).unwrap();
        fs::write(&password_path, b"wrong").unwrap();
        let server = Server::bind(
            &destination,
            Settings {
                tls_cert: Some(cert_path.clone()),
                tls_key: Some(key_path.clone()),
                users: Some(users_path),
                port: Some(0),
                bind: Some("127.0.0.1".into()),
                ..Settings::default()
            },
        )
        .unwrap();
        let address = server.local_addr().to_string();
        std::thread::spawn(move || {
            let _ = server.serve();
        });
        let mut settings = Settings {
            tls_ca: Some(cert_path.clone()),
            tls_server_name: Some("localhost".into()),
            username: Some("alice".into()),
            password_file: Some(password_path.clone()),
            batch_mib: Some(1),
            ..Settings::default()
        };
        let mut bad_name = settings.clone();
        bad_name.tls_server_name = Some("wrong.example".into());
        assert!(run_client(&address, &source, &bad_name, &|_| true).is_err());
        let mut no_user = settings.clone();
        no_user.username = None;
        no_user.password_file = None;
        assert!(run_client(&address, &source, &no_user, &|_| true).is_err());
        let mut no_tls = settings.clone();
        no_tls.tls_ca = None;
        no_tls.tls_server_name = None;
        assert!(run_client(&address, &source, &no_tls, &|_| true).is_err());
        settings.username = Some("unknown".into());
        assert!(run_client(&address, &source, &settings, &|_| true).is_err());
        settings.username = Some("alice".into());
        for _ in 0..5 {
            assert!(run_client(&address, &source, &settings, &|_| true).is_err());
        }
        fs::write(&password_path, b"correct").unwrap();
        assert!(run_client(&address, &source, &settings, &|_| true).is_err());
        settings.username = Some("bob".into());
        let stats = run_client(&address, &source, &settings, &|_| true).unwrap();
        assert_eq!(stats.files, 2);
        assert_eq!(
            fs::read(destination.join("source").join("first")).unwrap(),
            first
        );
        assert_eq!(
            fs::read(destination.join("source").join("second")).unwrap(),
            second
        );

        let destination = base.path().join("tls-only");
        let server = Server::bind(
            &destination,
            Settings {
                tls_cert: Some(cert_path),
                tls_key: Some(key_path),
                password: Some("shared secret".into()),
                port: Some(0),
                bind: Some("127.0.0.1".into()),
                ..Settings::default()
            },
        )
        .unwrap();
        let address = server.local_addr().to_string();
        std::thread::spawn(move || {
            let _ = server.serve();
        });
        assert!(run_client(&address, &source, &settings, &|_| true).is_err());
        settings.username = None;
        settings.password_file = None;
        settings.password = Some("shared secret".into());
        assert_eq!(
            run_client(&address, &source, &settings, &|_| true)
                .unwrap()
                .files,
            2
        );
        assert_eq!(
            fs::read(destination.join("source").join("first")).unwrap(),
            first
        );
    }

    #[test]
    fn server_rejects_incomplete_tls_authentication_settings() {
        let base = tempfile::tempdir().unwrap();
        let users = base.path().join("users.txt");
        fs::write(&users, b"ignored").unwrap();
        assert!(
            Server::bind(
                base.path(),
                Settings {
                    users: Some(users),
                    ..Settings::default()
                }
            )
            .is_err()
        );
        assert!(
            Server::bind(
                base.path(),
                Settings {
                    tls_cert: Some(base.path().join("cert.pem")),
                    ..Settings::default()
                }
            )
            .is_err()
        );
    }

    #[test]
    fn pack_client_saves_a_complete_archive_on_the_server() {
        let _cwd_test = CWD_TEST_LOCK.lock().unwrap();
        let base = std::env::temp_dir().join(format!("zcopy-pack-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let source = base.join("packed-source");
        let destination = base.join("destination");
        fs::create_dir_all(&source).unwrap();
        fs::write(source.join("first.txt"), vec![b'a'; 1 << 20]).unwrap();
        fs::write(source.join("second.txt"), vec![b'b'; 1 << 20]).unwrap();
        let address = start(&destination, None, None);

        let stats = run_client_with_mode(
            &address,
            &source,
            &Settings {
                batch_mib: Some(1),
                ..client_settings(None)
            },
            true,
            &|_| true,
        )
        .unwrap();
        let archive = destination.join("packed-source.zar");
        assert_eq!(stats.files, 2);
        assert!(archive.is_file());
        assert!(!destination.join("packed-source").exists());

        let extracted = base.join("verify");
        fs::create_dir_all(&extracted).unwrap();
        zarlib::operations::extract_archive_with_passwords_progress_and_filters(
            archive.to_str().unwrap(),
            &extracted,
            zarlib::operations::ExtractionOptions {
                dry_run: false,
                to: None,
                collision_policy: zarlib::operations::CollisionPolicy::Error,
                existing_policy: zarlib::operations::ExistingPolicy::Overwrite,
                restore_metadata: false,
                restore_symlinks: false,
                allow_external_link_targets: false,
                restore_devices: false,
                strip_top_level: false,
            },
            &zarlib::operations::PasswordSet::new(None),
            None,
            &zarlib::operations::FilterSet::default(),
        )
        .unwrap();
        assert_eq!(
            fs::metadata(extracted.join("packed-source/first.txt"))
                .unwrap()
                .len(),
            1 << 20
        );
        assert_eq!(
            fs::metadata(extracted.join("packed-source/second.txt"))
                .unwrap()
                .len(),
            1 << 20
        );

        let empty_source = base.join("empty-source");
        fs::create_dir_all(&empty_source).unwrap();
        let stats = run_client_with_mode(
            &address,
            &empty_source,
            &client_settings(None),
            true,
            &|_| true,
        )
        .unwrap();
        assert_eq!(stats.files, 1);
        let empty_archive = destination.join("empty-source.zar");
        assert!(empty_archive.is_file());
        let empty_extracted = base.join("verify-empty");
        fs::create_dir_all(&empty_extracted).unwrap();
        zarlib::operations::extract_archive_with_passwords_progress_and_filters(
            empty_archive.to_str().unwrap(),
            &empty_extracted,
            zarlib::operations::ExtractionOptions {
                dry_run: false,
                to: None,
                collision_policy: zarlib::operations::CollisionPolicy::Error,
                existing_policy: zarlib::operations::ExistingPolicy::Overwrite,
                restore_metadata: false,
                restore_symlinks: false,
                allow_external_link_targets: false,
                restore_devices: false,
                strip_top_level: false,
            },
            &zarlib::operations::PasswordSet::new(None),
            None,
            &zarlib::operations::FilterSet::default(),
        )
        .unwrap();
        assert!(empty_extracted.join("empty-source").is_dir());

        fs::write(&archive, b"old packed archive").unwrap();
        let stats =
            run_client_with_mode(&address, &source, &client_settings(None), true, &|_| true)
                .unwrap();
        assert_eq!(stats.files, 2);
        assert_eq!(&fs::read(&archive).unwrap()[..4], b"ZAR0");
        fs::remove_dir_all(&base).unwrap();
    }

    // One sequential test because the client changes the process directory.
    #[test]
    fn syncs_missing_and_newer_files_with_and_without_password() {
        let _cwd_test = CWD_TEST_LOCK.lock().unwrap();
        let base = std::env::temp_dir().join(format!("zcopy-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let (src, dst) = (base.join("src"), base.join("dst"));
        fs::create_dir_all(src.join("a/b")).unwrap();
        fs::create_dir_all(src.join("empty")).unwrap();
        fs::write(src.join("one.txt"), "one").unwrap();
        fs::write(src.join("a/two.txt"), "two".repeat(1000)).unwrap();
        fs::write(src.join("a/b/three.txt"), "three").unwrap();
        let old = SystemTime::now() - Duration::from_secs(1000);
        for name in ["one.txt", "a/two.txt", "a/b/three.txt"] {
            fs::File::options()
                .write(true)
                .open(src.join(name))
                .unwrap()
                .set_modified(old)
                .unwrap();
        }
        let cwd = std::env::current_dir().unwrap();

        let address = start(&dst, None, None);
        let stats = run_client(&address, &src, &client_settings(None), &|_| true).unwrap();
        assert_eq!(stats.files, 4); // 3 files + 1 empty dir
        assert_eq!(
            fs::read_to_string(dst.join("src/a/b/three.txt")).unwrap(),
            "three"
        );
        assert!(dst.join("src/empty").is_dir());
        let mtime = |p: &Path| scan::mtime_secs(fs::metadata(p).unwrap().modified().unwrap());
        assert_eq!(mtime(&dst.join("src/one.txt")), mtime(&src.join("one.txt")));
        assert_eq!(std::env::current_dir().unwrap(), cwd);

        let stats = run_client(&address, &src, &client_settings(None), &|_| true).unwrap();
        assert_eq!((stats.files, stats.skipped), (0, 3));

        fs::write(src.join("one.txt"), "ONE!").unwrap();
        let stats = run_client(&address, &src, &client_settings(None), &|_| true).unwrap();
        assert_eq!((stats.files, stats.skipped), (1, 2));
        assert_eq!(fs::read_to_string(dst.join("src/one.txt")).unwrap(), "ONE!");

        // A restarted server rescans and reaches the same conclusion.
        let address = start(&dst, None, None);
        let stats = run_client(&address, &src, &client_settings(None), &|_| true).unwrap();
        assert_eq!(stats.files, 0);

        let (secure_dst, secret) = (base.join("secure"), Some("pw"));
        let address = start(&secure_dst, secret, None);
        let stats = run_client(&address, &src, &client_settings(secret), &|_| true).unwrap();
        assert_eq!(stats.files, 4);
        assert_eq!(
            fs::read_to_string(secure_dst.join("src/a/two.txt"))
                .unwrap()
                .len(),
            3000
        );
        assert!(run_client(&address, &src, &client_settings(Some("bad")), &|_| true).is_err());
        assert!(run_client(&address, &src, &client_settings(None), &|_| true).is_err());

        let address = start(&base.join("closed"), None, Some(vec!["192.0.2.1".into()]));
        assert!(run_client(&address, &src, &client_settings(None), &|_| true).is_err());
        let address = start(&base.join("open"), None, Some(vec!["127.0.0.1".into()]));
        assert!(run_client(&address, &src, &client_settings(None), &|_| true).is_ok());

        // A second client while another one is connected is warned and may decline.
        let address = start(&base.join("busy"), None, None);
        let mut holder = std::net::TcpStream::connect(&address).unwrap();
        let (_, _) = crate::server::read_hello(&mut holder).unwrap();
        let mut hold_writer =
            FrameWriter::new(holder.try_clone().unwrap(), None, DIR_CLIENT_TO_SERVER);
        let mut hold_reader = FrameReader::new(holder, None, DIR_SERVER_TO_CLIENT);
        hold_writer.send_msg(&Msg::Auth).unwrap();
        assert!(matches!(
            hold_reader.recv_msg().unwrap(),
            Msg::Manifest {
                active_clients: 0,
                ..
            }
        ));
        let seen = std::sync::atomic::AtomicU32::new(0);
        let declined = run_client(&address, &src, &client_settings(None), &|others| {
            seen.store(others, std::sync::atomic::Ordering::SeqCst);
            false
        });
        assert!(declined.is_err());
        assert_eq!(seen.load(std::sync::atomic::Ordering::SeqCst), 1);
        assert!(!base.join("busy/src/one.txt").exists());
        let stats = run_client(&address, &src, &client_settings(None), &|_| true).unwrap();
        assert_eq!(stats.files, 4);
        drop(hold_writer);
        drop(hold_reader);

        // Metadata is applied only when both sides enable it.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(src.join("one.txt"), fs::Permissions::from_mode(0o640)).unwrap();
            let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
            let with = Settings {
                metadata: Some(true),
                ..client_settings(None)
            };
            let server_settings = Settings {
                port: Some(0),
                bind: Some("127.0.0.1".into()),
                metadata: Some(true),
                ..Settings::default()
            };
            let server = Server::bind(&base.join("meta"), server_settings).unwrap();
            let address = server.local_addr().to_string();
            std::thread::spawn(move || {
                let _ = server.serve();
            });
            run_client(&address, &src, &with, &|_| true).unwrap();
            assert_eq!(mode(&base.join("meta/src/one.txt")), 0o640);
            let address = start(&base.join("nometa"), None, None);
            run_client(&address, &src, &with, &|_| true).unwrap();
            assert_ne!(mode(&base.join("nometa/src/one.txt")), 0o640);
        }

        assert_eq!(std::env::current_dir().unwrap(), cwd);
        fs::remove_dir_all(&base).unwrap();
    }
}
