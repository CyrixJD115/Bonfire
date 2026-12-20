//! A window and a tray are clients of the same loopback API. Keep the OS lock
//! for the life of a hosted engine, or reattach when a service restarts.
use std::net::{IpAddr, SocketAddr};
use std::sync::RwLock;
use std::time::Duration;

use anyhow::{Result, bail};
use bonfire_core::{Bonfire, Paths, instance};
use reqwest::{Client, Method};
use serde_json::{Value, json};
use tauri::{AppHandle, Manager};

pub struct Host {
    pub url: String,
    _guard: Option<instance::Guard>,
}

impl Host {
    pub async fn connect(paths: &Paths, client_only: bool) -> Result<Self> {
        for _ in 0..60 {
            if let Some(rt) = instance::running(paths) {
                return Ok(Self { url: rt.url, _guard: None });
            }
            if !client_only && let Some(guard) = instance::acquire(paths)? {
                let paths = paths.clone();
                let engine = tokio::task::spawn_blocking(move || Bonfire::open(paths)).await??;
                let cfg = engine.config();
                let ip: IpAddr = cfg.server.bind.trim_matches(['[', ']']).parse()?;
                let preferred = SocketAddr::new(ip, cfg.server.port);
                let (addr, _) = match bonfire_server::bind(engine.clone(), preferred).await {
                    Ok(ok) => ok,
                    Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => {
                        bonfire_server::bind(engine.clone(), SocketAddr::from(([127, 0, 0, 1], 0))).await?
                    }
                    Err(e) => return Err(e.into()),
                };
                let mut local = addr;
                if local.ip().is_unspecified() {
                    local.set_ip(if addr.is_ipv6() {
                        std::net::Ipv6Addr::LOCALHOST.into()
                    } else {
                        std::net::Ipv4Addr::LOCALHOST.into()
                    });
                }
                let url = format!("http://{local}");
                guard.publish(&url, "desktop")?;
                bonfire_core::watch::start(engine.clone());
                if cfg.scan.on_startup {
                    tokio::spawn(async move {
                        match engine.scan(false).await {
                            Ok(r) => {
                                let _ = engine.db.set_meta("last_scan_report", &json!(r).to_string());
                                bonfire_core::art::fetch_missing(&engine).await;
                            }
                            Err(e) => engine.log("error", "scan", None, &format!("Scan failed: {e}"), json!({})),
                        }
                    });
                }
                return Ok(Self { url, _guard: Some(guard) });
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        bail!("The Bonfire service did not publish its address")
    }
}

pub struct Desktop {
    host: RwLock<Host>,
    http: Client,
    pub paths: Paths,
    pub client_only: bool,
}

impl Desktop {
    pub fn new(host: Host, paths: Paths, client_only: bool) -> Result<Self> {
        let http = Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(60))
            .build()?;
        Ok(Self { host: RwLock::new(host), paths, client_only, http })
    }

    pub fn url(&self) -> String {
        self.host.read().unwrap_or_else(std::sync::PoisonError::into_inner).url.clone()
    }

    pub async fn reconnect(&self, app: &AppHandle) -> Result<()> {
        if self.host.read().unwrap_or_else(std::sync::PoisonError::into_inner)._guard.is_some() {
            return Ok(());
        }
        let next = Host::connect(&self.paths, self.client_only).await?;
        let changed = next.url != self.url();
        *self.host.write().unwrap_or_else(std::sync::PoisonError::into_inner) = next;
        if changed {
            crate::allow_frame(app, &self.url());
            for (id, w) in app.webview_windows() {
                w.navigate(crate::window_url(&self.url(), id == "panel")?)?;
            }
        }
        Ok(())
    }

    pub async fn request(&self, method: Method, path: &str, body: Value) -> Result<Value> {
        let mut req = self.http.request(method, format!("{}/api/v1/{path}", self.url())).header("x-bonfire", "1");
        if !body.is_null() {
            req = req.json(&body);
        }
        let response = req.send().await?;
        let status = response.status();
        let result: Value = response.json().await?;
        if !status.is_success() || result["status"] == "error" || result["status"] == "no_saves" {
            bail!("{}", result["error"].as_str().or_else(|| result["message"].as_str()).unwrap_or("Request failed"));
        }
        Ok(result)
    }
}
