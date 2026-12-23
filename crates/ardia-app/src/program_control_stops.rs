use ardia_telemetry::Consent;
use serde_json::Value;

use super::{ControlStop, ControlStopKind, ProgramControlBook, Queued};
use crate::coordinator::AppCoordinator;

pub(crate) const SLOW_START_RETRIES: u8 = 3;

const PUBLISH_STEPS: [(&str, &str); 12] = [
    ("account", "cli_control_publish_step_account"),
    ("openFolder", "cli_control_publish_step_open_folder"),
    ("readFolder", "cli_control_publish_step_read_folder"),
    ("folderLink", "cli_control_publish_step_folder_link"),
    ("notLocal", "cli_control_publish_step_not_local"),
    ("noPermissions", "cli_control_publish_step_no_permissions"),
    ("owner", "cli_control_publish_step_owner"),
    ("accessList", "cli_control_publish_step_access_list"),
    ("create", "cli_control_publish_step_create"),
    ("notPrivate", "cli_control_publish_step_not_private"),
    ("write", "cli_control_publish_step_write"),
    ("rename", "cli_control_publish_step_rename"),
];

pub(super) fn publish_counts(status: &Value) -> [Option<&'static str>; 2] {
    let step = status
        .get("publishStep")
        .and_then(Value::as_str)
        .and_then(|step| PUBLISH_STEPS.iter().find(|(name, _)| *name == step))
        .map(|(_, field)| *field);
    let error = status
        .get("publishError")
        .and_then(Value::as_i64)
        .filter(|code| step.is_some() && *code != 0)
        .map(|code| match (cfg!(windows), code) {
            (true, 5) | (false, 1 | 13) => "cli_control_publish_error_access_denied",
            (true, 32 | 33) => "cli_control_publish_error_sharing_violation",
            _ => "cli_control_publish_error_other",
        });
    [step, error]
}

impl ProgramControlBook {
    pub fn retries_slow_start(&mut self, stop: &ControlStop, consent: Option<Consent>) -> bool {
        let slow_start = ControlStopKind::of(&stop.reason) == ControlStopKind::Deadline;
        let mut writes = self.writes.lock();
        let still_authorised =
            writes.latest_request == stop.authorised_by && writes.applied_on == Some(true);
        if !slow_start || !still_authorised || writes.slow_start_retries >= SLOW_START_RETRIES {
            writes.slow_start_retries = 0;
            return false;
        }
        writes.slow_start_retries += 1;
        writes.latest_request += 1;
        let request = writes.latest_request;
        writes.queue.push_back(Queued {
            request,
            on: true,
            first: false,
            consent,
        });
        true
    }
}

impl AppCoordinator {
    pub(super) fn stop_or_retry(&self, stop: &ControlStop) {
        let consent = ardia_telemetry::counts::consent_in_scope();
        let retrying = self
            .bridge
            .lock()
            .program_control
            .retries_slow_start(stop, consent);
        if !retrying {
            self.stop_itself(stop);
            return;
        }
        log::info!(
            "control: the engine's control server was slow to start ({}); asking it again",
            stop.reason
        );
        ardia_telemetry::counts::count("cli_control_slow_start_retries");
        self.sync_control_server();
    }

    fn stop_itself(&self, stop: &ControlStop) {
        if !self.commit_app_off(stop.authorised_by) {
            return;
        }
        log::warn!(
            "control: turned off because the engine's control server failed: {}",
            stop.reason
        );
        ardia_telemetry::counts::count("cli_control_failures");
        ardia_telemetry::counts::count(stop.failure.counter());
        ardia_telemetry::counts::count(ControlStopKind::of(&stop.reason).counter());
        for field in stop.publish_counts.into_iter().flatten() {
            ardia_telemetry::counts::count(field);
        }
        self.bridge.lock().program_control.stopping_for_failure();
        self.sync_control_server();
    }

    pub(crate) fn control_quit_cancelled(&self) {
        let deferred = self.bridge.lock().program_control.take_deferred_stop();
        if let Some(stop) = deferred
            && self.program_control_on()
        {
            ardia_telemetry::counts::counting_under(stop.consent, || {
                self.stop_or_retry(&stop.stop)
            });
        }
    }
}
