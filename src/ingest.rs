use std::{
    io::{Cursor, Read as _},
    net::SocketAddr,
    thread,
};

use tiny_http::{Header, Method, Response, Server};

use crate::graph::Snapshot;

const DEFAULT_PORT: u16 = 7331;
const PORT_VARIABLE: &str = "DISCHOUND_PORT";
const PATH: &str = "/api/ingest";
const MAX_BODY_BYTES: u64 = 64 * 1024 * 1024;
const EMPTY_SNAPSHOT: &[u8] = br#"{"nodes":[]}"#;
const CORS_HEADERS: [(&str, &str); 3] = [
    ("Access-Control-Allow-Origin", "*"),
    ("Access-Control-Allow-Methods", "GET, POST, OPTIONS"),
    ("Access-Control-Allow-Headers", "Content-Type"),
];

fn port() -> u16 {
    std::env::var(PORT_VARIABLE)
        .ok()
        .and_then(|port| port.parse().ok())
        .filter(|&port| port != 0)
        .unwrap_or(DEFAULT_PORT)
}

pub fn listen(
    saved: Option<&Snapshot>,
    snapshot_sender: async_channel::Sender<Snapshot>,
) -> Result<SocketAddr, String> {
    let port = port();
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let server = Server::http(addr).map_err(|error| {
        if error
            .downcast_ref::<std::io::Error>()
            .is_some_and(|error| error.kind() == std::io::ErrorKind::AddrInUse)
        {
            format!(
                "Port {port} is already in use. Close the program using it, or start Dischound \
                 with DISCHOUND_PORT set to another port and use the same port in the plugin."
            )
        } else {
            format!("Couldn’t listen on port {port}: {error}")
        }
    })?;
    let mut current = saved.and_then(|snapshot| serde_json::to_vec(snapshot).ok());

    thread::Builder::new()
        .name("ingest".into())
        .spawn(move || {
            for mut request in server.incoming_requests() {
                let response = match (request.method(), request.url()) {
                    (Method::Options, _) => Response::from_string("").with_status_code(204),
                    (Method::Get, PATH) => {
                        json_response(current.clone().unwrap_or_else(|| EMPTY_SNAPSHOT.to_vec()))
                    }
                    (Method::Post, PATH) => match read_snapshot(&mut request) {
                        Ok((snapshot, body)) => {
                            if snapshot.has_friends() {
                                current = Some(body);
                            }
                            if snapshot_sender.send_blocking(snapshot).is_err() {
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
        .map_err(|error| format!("Couldn’t start the listener: {error}"))?;

    Ok(addr)
}

fn read_snapshot(request: &mut tiny_http::Request) -> Result<(Snapshot, Vec<u8>), String> {
    let mut body = Vec::new();
    request
        .as_reader()
        .take(MAX_BODY_BYTES)
        .read_to_end(&mut body)
        .map_err(|error| format!("could not read the request body: {error}"))?;
    let snapshot = serde_json::from_slice(&body)
        .map_err(|error| format!("could not parse the snapshot: {error}"))?;
    Ok((snapshot, body))
}

fn json_response(body: Vec<u8>) -> Response<Cursor<Vec<u8>>> {
    let response = Response::from_data(body);
    match Header::from_bytes(&b"Content-Type"[..], &b"application/json"[..]) {
        Ok(header) => response.with_header(header),
        Err(()) => response,
    }
}

fn with_cors<R: std::io::Read>(response: Response<R>) -> Response<R> {
    CORS_HEADERS
        .iter()
        .filter_map(|(name, value)| Header::from_bytes(name.as_bytes(), value.as_bytes()).ok())
        .fold(response, Response::with_header)
}
