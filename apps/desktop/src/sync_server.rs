//! Explicit CLI server, independent of the desktop vault and MCP listener.
mod dav;
mod db;
pub(super) mod named;
pub(crate) use db::SyncHistory;
mod site;

use base64::Engine;
use hyper_util::rt::TokioIo;
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use sha2::{Digest, Sha256};
use std::{
    ffi::OsString,
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio_rustls::{
    TlsAcceptor,
    rustls::{
        ServerConfig,
        pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject},
    },
};

struct Error(u16);
type Dav<T> = Result<T, Error>;
impl From<rusqlite::Error> for Error {
    fn from(_: rusqlite::Error) -> Self {
        Error(500)
    }
}

fn href(path: &str) -> String {
    let encoded = path
        .split('/')
        .map(|s| utf8_percent_encode(s, NON_ALPHANUMERIC).to_string())
        .collect::<Vec<_>>()
        .join("/");
    format!("/vault/{encoded}")
}
fn positive(v: &OsString) -> Result<i64, String> {
    v.to_str()
        .and_then(|s| s.parse::<i64>().ok())
        .filter(|n| *n > 0)
        .ok_or_else(|| "Нужен положительный номер версии".into())
}

pub(crate) fn archive_key() -> Result<vault::pair::webdav::ArchiveKey, String> {
    use std::io::IsTerminal;
    let input = std::io::stdin();
    if input.is_terminal() {
        return Err("Передайте ключ из менеджера секретов через стандартный ввод".into());
    }
    vault::pair::webdav::ArchiveKey::from_reader(input.lock())
}

pub fn run(cmd: &str, args: Vec<OsString>) -> Result<(), String> {
    if cmd == "sync:key" && args.is_empty() {
        println!("{}", vault::pair::webdav::generate_sync_key()?);
        return Ok(());
    }
    let Some(dir) = args.first() else {
        return Err("Укажите отдельную папку базы".into());
    };
    let root = Path::new(dir);
    match (cmd, args.as_slice()) {
        ("publish:init", [_]) => {
            site::open(root, true)?;
            println!("Создана отдельная база сайта. Сервер не запущен.");
            Ok(())
        }
        ("sync:init", [_]) => {
            db::open(root, true)?;
            println!("База CheKak Sync создана. Сервер не запущен.");
            Ok(())
        }
        ("sync:backup", [_, destination]) => {
            let source = db::open(root, false)?;
            let mut copy = db::open(Path::new(destination), true)?;
            // An interrupted backup must not look like a valid empty vault.
            copy.execute_batch("PRAGMA application_id=0;")
                .map_err(|e| e.to_string())?;
            let backup =
                rusqlite::backup::Backup::new(&source, &mut copy).map_err(|e| e.to_string())?;
            backup
                .run_to_completion(256, Duration::from_millis(20), None)
                .map_err(|e| e.to_string())?;
            drop(backup);
            let integrity: String = copy
                .query_row("PRAGMA quick_check", [], |row| row.get(0))
                .map_err(|e| e.to_string())?;
            if integrity != "ok" {
                return Err("Ошибка целостности резервной копии".into());
            }
            println!("Копия базы CheKak Sync сохранена");
            Ok(())
        }
        ("sync:serve" | "publish:serve", [_, cert, key, rest @ ..]) if rest.len() <= 1 => {
            let public = cmd == "publish:serve";
            let bind = match rest.first() {
                Some(s) => s.to_str().ok_or("Некорректный адрес")?,
                None if public => "127.0.0.1:9443",
                None => "127.0.0.1:8443",
            }
            .parse::<std::net::SocketAddr>()
            .map_err(|_| "Укажите IP:порт")?;
            let variable = if public {
                "CKOBS_PUBLISH_PASSWORD"
            } else {
                "CKOBS_SYNC_PASSWORD"
            };
            let password = std::env::var(variable)
                .map_err(|_| format!("Задайте {variable} для входа ckobs"))?;
            if password.len() < 24 || password.len() > 512 || password.chars().any(char::is_control)
            {
                return Err("Пароль сервера должен содержать от 24 до 512 байт".into());
            }
            let auth = format!(
                "Basic {}",
                base64::engine::general_purpose::STANDARD.encode(format!("ckobs:{password}"))
            );
            let secret: [u8; 32] = Sha256::digest(auth.as_bytes()).into();
            drop(password);
            drop(auth);
            let chain = CertificateDer::pem_file_iter(cert)
                .map_err(|_| "Не удалось прочитать сертификат PEM")?
                .collect::<Result<Vec<_>, _>>()
                .map_err(|_| "Некорректная цепочка сертификатов")?;
            let key =
                PrivateKeyDer::from_pem_file(key).map_err(|_| "Не удалось прочитать ключ PEM")?;
            let tls = ServerConfig::builder_with_provider(Arc::new(
                tokio_rustls::rustls::crypto::aws_lc_rs::default_provider(),
            ))
            .with_safe_default_protocol_versions()
            .map_err(|_| "Нет поддержки TLS")?
            .with_no_client_auth()
            .with_single_cert(chain, key)
            .map_err(|_| "Проверьте сертификат и ключ")?;
            let acceptor = TlsAcceptor::from(Arc::new(tls));
            let db = Arc::new(Mutex::new(if public {
                site::open(root, false)?
            } else {
                db::open(root, false)?
            }));
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .max_blocking_threads(4)
                .build()
                .map_err(|e| e.to_string())?;
            runtime.block_on(async move {
                let listener = tokio::net::TcpListener::bind(bind)
                    .await
                    .map_err(|e| e.to_string())?;
                eprintln!(
                    "{} · HTTPS · {} · Ctrl+C",
                    if public {
                        "CheKak Publish · /index.html"
                    } else {
                        "CheKak Sync · /vault/"
                    },
                    listener.local_addr().map_err(|e| e.to_string())?
                );
                let slots = Arc::new(tokio::sync::Semaphore::new(8));
                loop {
                    let permit = slots
                        .clone()
                        .acquire_owned()
                        .await
                        .map_err(|_| "Сервер остановлен")?;
                    let (socket, _) = listener.accept().await.map_err(|e| e.to_string())?;
                    let acceptor = acceptor.clone();
                    let db = db.clone();
                    tokio::spawn(async move {
                        let _permit = permit;
                        let Ok(Ok(stream)) =
                            tokio::time::timeout(Duration::from_secs(8), acceptor.accept(socket))
                                .await
                        else {
                            return;
                        };
                        let service = hyper::service::service_fn(move |request| {
                            dav::handle(request, db.clone(), secret, public)
                        });
                        let connection = hyper::server::conn::http1::Builder::new()
                            .keep_alive(false)
                            .max_buf_size(32768)
                            .serve_connection(TokioIo::new(stream), service);
                        let _ = tokio::time::timeout(Duration::from_secs(60), connection).await;
                    });
                }
            })
        }
        ("sync:status", [_]) => {
            let state = db::status(&db::snapshot(root)?)
                .map_err(|_| "Не удалось прочитать состояние базы")?;
            println!("{state}");
            Ok(())
        }
        ("sync:deleted", [_, flags @ ..]) => {
            let total = match flags {
                [] => false,
                [flag] if flag == "total" => true,
                _ => return Err("Для sync:deleted доступен только флаг total".into()),
            };
            let db = db::snapshot(root)?;
            db::deleted(&db, total, std::io::stdout().lock())
                .map_err(|_| "Не удалось вывести список удалённых файлов".into())
        }
        ("sync:history", [_, name, flag]) if flag == "total" => {
            let path = name.to_str().ok_or("Некорректное имя")?;
            let count = db::history_total(&db::snapshot(root)?, path)
                .map_err(|_| "Не удалось прочитать историю")?;
            println!("{count}");
            Ok(())
        }
        ("sync:read", [_, name, version, flags @ ..]) => {
            use std::io::Write;
            let name = name.to_str().ok_or("Некорректное имя")?;
            let id = positive(version)?;
            let key = match flags {
                [] => None,
                [flag] if flag == "key-stdin" => Some(archive_key()?),
                _ => return Err("Ожидается только флаг key-stdin".into()),
            };
            let text = SyncHistory::open(root, name, key)?.read(id)?;
            std::io::stdout()
                .lock()
                .write_all(text.as_bytes())
                .map_err(|e| e.to_string())
        }
        ("sync:history", [_, name, ..]) if args.len() <= 3 => {
            let name = name.to_str().ok_or("Некорректное имя")?;
            let before = args.get(2).map(positive).transpose()?.unwrap_or(i64::MAX);
            db::history(&db::snapshot(root)?, name, before)
                .map_err(|_| "Не удалось прочитать историю".into())
        }
        ("sync:restore", [_, name, old, current]) => {
            let name = name.to_str().ok_or("Некорректное имя")?;
            let version = db::restore(
                &mut db::open(root, false)?,
                name,
                positive(old)?,
                positive(current)?,
            )
            .map_err(|e| match e.0 {
                412 => "Текущая версия изменилась",
                404 => "Версия файла отсутствует",
                _ => "Восстановление не выполнено",
            })?;
            println!("{}", serde_json::json!({"path":name,"version":version}));
            Ok(())
        }
        _ => Err("Проверьте параметры сервера · ckobs --help".into()),
    }
}
