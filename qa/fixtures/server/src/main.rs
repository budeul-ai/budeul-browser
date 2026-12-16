//! `budeul-browser-fixture`: serves the fixture site of `qa/fixtures/site/` for the end-to-end tests, on
//! two origins that are two different sites, as `qa/fixtures/site/README.md` specifies:
//!
//! - `ORIGIN_A` `http://127.0.0.1:<port-a>`, bound on 127.0.0.1;
//! - `ORIGIN_B` `http://localhost:<port-b>`, bound on 127.0.0.1 and, when it exists, on `[::1]`.
//!
//! Test-only: it runs inside the test container next to the daemon and is never part of the
//! product image.

mod endpoints;
mod form;
mod server;
mod signin;
mod site;
mod workflows;

use std::io;
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

use clap::Parser;
use tokio::net::TcpListener;

use crate::site::Site;

#[derive(Parser)]
#[command(
    name = "budeul-browser-fixture",
    version,
    about = "Serve the budeul-browser fixture site on two origins (tests only)"
)]
struct Args {
    /// The fixture directory, the one with index.html.
    #[arg(long, value_name = "DIR")]
    root: PathBuf,
    /// The port of `ORIGIN_A`, `http://127.0.0.1:<port>`.
    #[arg(long, value_name = "PORT", default_value_t = 18080)]
    port_a: u16,
    /// The port of `ORIGIN_B`, `http://localhost:<port>`.
    #[arg(long, value_name = "PORT", default_value_t = 18081)]
    port_b: u16,
}

fn main() -> ExitCode {
    let args = Args::parse();
    if !args.root.join("index.html").is_file() {
        eprintln!(
            "budeul-browser-fixture: {} has no index.html",
            args.root.display()
        );
        return ExitCode::FAILURE;
    }
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("budeul-browser-fixture: cannot start the async runtime: {error}");
            return ExitCode::FAILURE;
        }
    };
    match runtime.block_on(run(args)) {
        Ok(never) => match never {},
        Err(error) => {
            eprintln!("budeul-browser-fixture: {error}");
            ExitCode::FAILURE
        }
    }
}

async fn run(args: Args) -> io::Result<std::convert::Infallible> {
    let a = bind(SocketAddr::from((Ipv4Addr::LOCALHOST, args.port_a))).await?;
    let b = bind(SocketAddr::from((Ipv4Addr::LOCALHOST, args.port_b))).await?;
    let port_b = b.local_addr()?.port();
    // Chromium may try ::1 first for localhost; without IPv6 loopback, 127.0.0.1 is enough.
    let b6 = match bind(SocketAddr::from((Ipv6Addr::LOCALHOST, port_b))).await {
        Ok(listener) => Some(listener),
        Err(error) => {
            eprintln!("budeul-browser-fixture: ORIGIN_B only on 127.0.0.1: {error}");
            None
        }
    };
    let origin_a = format!("http://127.0.0.1:{}", a.local_addr()?.port());
    let origin_b = format!("http://localhost:{port_b}");
    println!(
        "budeul-browser-fixture: serving {} as ORIGIN_A {origin_a} and ORIGIN_B {origin_b}",
        args.root.display()
    );
    let site = Arc::new(Site::new(args.root, origin_a, origin_b));
    tokio::spawn(server::serve(b, Arc::clone(&site)));
    if let Some(b6) = b6 {
        tokio::spawn(server::serve(b6, Arc::clone(&site)));
    }
    match server::serve(a, site).await {}
}

async fn bind(address: SocketAddr) -> io::Result<TcpListener> {
    TcpListener::bind(address).await.map_err(|error| {
        io::Error::new(error.kind(), format!("cannot listen on {address}: {error}"))
    })
}
