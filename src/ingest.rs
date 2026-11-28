//! Local HTTP endpoint the Vesktop plugin posts snapshots to.

use std::{io::Read as _, net::SocketAddr, thread};

use tiny_http::{Header, Method, Response, Server};

use crate::graph::Snapshot;

/// Matches the plugin's default port setting.
const DEFAULT_PORT: u16 = 7331;
const PATH: &str = "/api/ingest";
/// Generous for 1000 friends with full mutual lists.
const MAX_BODY: u64 = 64 * 1024 * 1024;

/// `DISCHOUND_PORT` when set to a valid port, otherwise the default. Change
/// the plugin's port setting to match.
fn port() -> u16 {
    std::env::var("DISCHOUND_PORT")
        .ok()
        .and_then(|port| port.parse().ok())
        .filter(|&port| port != 0)
        .unwrap_or(DEFAULT_PORT)
}

/// Starts listening on localhost and forwards each snapshot to `tx`. The
/// listener thread runs until `tx`'s receiver is dropped.
pub fn listen(tx: async_channel::Sender<Snapshot>) -> Result<SocketAddr, String> {
    let port = port();
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let server = Server::http(addr).map_err(|err| {
        if err
            .downcast_ref::<std::io::Error>()
            .is_some_and(|err| err.kind() == std::io::ErrorKind::AddrInUse)
        {
            format!(
                "Port {port} is already in use. Close the program using it, or start Dischound \
                 with DISCHOUND_PORT set to another port and use the same port in the plugin."
            )
        } else {
            format!("Couldn’t listen on port {port}: {err}")
        }
    })?;

    thread::Builder::new()
        .name("ingest".into())
        .spawn(move || {
            for mut request in server.incoming_requests() {
                let response = match (request.method(), request.url()) {
                    (Method::Options, _) => Response::from_string("").with_status_code(204),
                    (Method::Post, PATH) => match read_snapshot(&mut request) {
                        Ok(snapshot) => {
                            if tx.send_blocking(snapshot).is_err() {
                                return;
                            }
                            Response::from_string("ok")
                        }
                        Err(message) => Response::from_string(message).with_status_code(400),
                    },
                    _ => Response::from_string("not found").with_status_code(404),
                };
                let _ = request.respond(with_cors(response));
            }
        })
        .map_err(|err| format!("Couldn’t start the listener: {err}"))?;

    Ok(addr)
}

fn read_snapshot(request: &mut tiny_http::Request) -> Result<Snapshot, String> {
    let mut body = Vec::new();
    request
        .as_reader()
        .take(MAX_BODY)
        .read_to_end(&mut body)
        .map_err(|err| format!("couldn't read body: {err}"))?;
    serde_json::from_slice(&body).map_err(|err| format!("invalid snapshot: {err}"))
}

fn with_cors<R: std::io::Read>(response: Response<R>) -> Response<R> {
    let header = |name: &str, value: &str| {
        Header::from_bytes(name.as_bytes(), value.as_bytes()).expect("static header is valid")
    };
    response
        .with_header(header("Access-Control-Allow-Origin", "*"))
        .with_header(header("Access-Control-Allow-Methods", "POST, OPTIONS"))
        .with_header(header("Access-Control-Allow-Headers", "Content-Type"))
}
