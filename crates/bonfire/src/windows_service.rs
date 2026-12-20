//! The Windows service hosts only the engine. The tray lives in the interactive session.
use std::ffi::OsString;
use std::sync::OnceLock;
use std::time::Duration;

use anyhow::{Result, ensure};
use clap::Parser;
use windows_service::service::{
    ServiceControl, ServiceControlAccept, ServiceExitCode, ServiceState, ServiceStatus, ServiceType,
};
use windows_service::service_control_handler::{self, ServiceControlHandlerResult, ServiceStatusHandle};
use windows_service::{define_windows_service, service_dispatcher};

const NAME: &str = "Bonfire";
static STATUS: OnceLock<ServiceStatusHandle> = OnceLock::new();
static STOP: tokio::sync::Notify = tokio::sync::Notify::const_new();

define_windows_service!(entry, service_main);

pub fn dispatch() -> Result<()> {
    service_dispatcher::start(NAME, entry)?;
    Ok(())
}

fn report(state: ServiceState, code: u32) -> Result<()> {
    if let Some(handle) = STATUS.get() {
        let pending = matches!(state, ServiceState::StartPending | ServiceState::StopPending);
        handle.set_service_status(ServiceStatus {
            service_type: ServiceType::OWN_PROCESS,
            current_state: state,
            controls_accepted: if state == ServiceState::Running {
                ServiceControlAccept::STOP | ServiceControlAccept::SHUTDOWN
            } else {
                ServiceControlAccept::empty()
            },
            exit_code: ServiceExitCode::Win32(code),
            checkpoint: u32::from(pending),
            wait_hint: Duration::from_secs(if pending { 60 } else { 0 }),
            process_id: None,
        })?;
    }
    Ok(())
}

pub fn ready() -> Result<()> {
    report(ServiceState::Running, 0)
}

pub async fn shutdown() {
    STOP.notified().await;
    let _ = report(ServiceState::StopPending, 0);
}

fn service_main(_: Vec<OsString>) {
    let result = run();
    if let Err(err) = &result {
        tracing::error!("Bonfire service failed: {err:#}");
    }
    let _ = report(ServiceState::Stopped, u32::from(result.is_err()));
}

fn run() -> Result<()> {
    let handle = service_control_handler::register(NAME, |event| match event {
        ServiceControl::Stop | ServiceControl::Shutdown => {
            STOP.notify_one();
            ServiceControlHandlerResult::NoError
        }
        ServiceControl::Interrogate => ServiceControlHandlerResult::NoError,
        _ => ServiceControlHandlerResult::NotImplemented,
    })?;
    let _ = STATUS.set(handle);
    report(ServiceState::StartPending, 0)?;
    let cli = super::Cli::parse();
    ensure!(cli.home.as_ref().is_some_and(|p| p.is_absolute()), "The service needs an absolute --home");
    ensure!(matches!(cli.cmd, Some(super::Cmd::Serve { .. }) | None), "The service only runs serve");
    super::run_cli(cli)
}
