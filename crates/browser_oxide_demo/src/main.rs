//! `browser-oxide-demo`: serves the demo on 127.0.0.1.

use std::net::SocketAddr;
use std::path::PathBuf;

#[tokio::main]
async fn main() {
    let port: u16 = std::env::var("BROWSER_OXIDE_DEMO_PORT")
        .ok()
        .and_then(|p| p.parse().ok())
        .unwrap_or(3200);
    let static_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("static");
    let state = match browser_oxide_demo::AppState::new() {
        Ok(state) => state,
        Err(e) => {
            eprintln!("cannot start: {e}");
            std::process::exit(1);
        }
    };
    let app = browser_oxide_demo::app(state, &static_dir);

    // Loopback only: the demo fetches URLs on request and must not be
    // reachable from other machines.
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let listener = match tokio::net::TcpListener::bind(addr).await {
        Ok(listener) => listener,
        Err(e) => {
            eprintln!(
                "cannot listen on port {port}: {e}\n\
                 Another program is using it. Stop that program, or choose a port:\n\
                 BROWSER_OXIDE_DEMO_PORT=3201 cargo run -p browser_oxide_demo"
            );
            std::process::exit(1);
        }
    };
    println!("BrowserOxide demo: http://{addr}");
    if let Err(e) = axum::serve(listener, app).await {
        eprintln!("server error: {e}");
        std::process::exit(1);
    }
}
