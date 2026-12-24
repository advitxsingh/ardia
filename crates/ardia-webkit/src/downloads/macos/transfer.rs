use std::io;
use std::time::Duration;

use objc2::Message as _;

use super::{
    AnyObject, Destination, DownloadFailureReason, Instant, NSString, NSURL, PathBuf, Phase,
    RcBlock, Retained, Weak, attach, background, copy_staged, detach, drop_staging, failure_phase,
    file_failure, give_destination, identity, key_of, mark_downloaded, msg_send, park_destination,
    report, resume_host, same, settle_staged, with_item,
};
use crate::downloads::{ResumeSource, ResumeStep, pause_settled, resume_source, resume_step};

pub(super) fn did_finish(download: &AnyObject) {
    let Some(key) = key_of(download) else {
        return;
    };
    detach(&key);
    settle(&key);
}

pub(super) fn settle(key: &str) {
    let snapshot = with_item(key, |item| {
        item.phase = Phase::Running;
        item.resume_queued = false;
        item.speed = 0.0;
        Some((
            item.staging.clone()?,
            item.staging_file()?,
            item.final_path.clone()?,
            item.replaces,
            item.url.clone(),
            item.referrer.clone(),
            item.private,
        ))
    });
    let Some(Some((staging, file, final_path, replaces, url, referrer, private))) = snapshot else {
        leave_failed(key, None);
        return;
    };
    mark_downloaded(&file, &url, referrer.as_deref(), private);
    match settle_staged(&staging, &file, &final_path, replaces, || {}) {
        Ok(placed) => {
            with_item(key, |item| {
                item.staging = None;
                item.path = placed.to_string_lossy().into_owned();
                item.filename = placed
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                item.phase = Phase::Finished;
                if let Ok(meta) = std::fs::metadata(&placed) {
                    item.received = meta.len() as i64;
                    item.total = meta.len() as i64;
                }
            });
            mark_downloaded(&placed, &url, referrer.as_deref(), private);
            report(key);
        }
        Err(error) if matches!(file.try_exists(), Ok(false)) => {
            drop_staging(key);
            leave_failed(key, file_failure(&error));
        }
        Err(error) if error.raw_os_error() == Some(libc::EXDEV) => {
            report(key);
            copy_across(key, file, final_path);
        }
        Err(error) => ask_again(key, &error),
    }
}

fn leave_failed(key: &str, reason: Option<DownloadFailureReason>) {
    with_item(key, |item| {
        item.phase = Phase::Failed(reason);
        item.staging = None;
    });
    report(key);
}

fn copy_across(key: &str, file: PathBuf, target: PathBuf) {
    let Some(uuid) = with_item(key, |item| item.uuid.clone()) else {
        return;
    };
    let owned = key.to_owned();
    let token = crate::counted::token();
    let started = crate::counted::thread_under("webkit-download-copy", token, move || {
        let copied = copy_staged(&file, &target, &uuid);
        let token = crate::counted::token();
        crate::counted::main_queue::later_under(token, Duration::ZERO, move || {
            copy_ended(&owned, copied);
        });
    });
    if let Err(error) = started {
        ask_again(key, &error);
    }
}

pub(super) fn copy_ended(key: &str, copied: io::Result<PathBuf>) {
    let staging = match copied {
        Ok(staging) => staging,
        Err(error) => {
            ask_again(key, &error);
            return;
        }
    };
    let left = with_item(key, |item| {
        if item.phase.is_done() {
            return None;
        }
        let left = item.staging.replace(staging.clone());
        if let Some(file) = item.staging_file() {
            item.path = file.to_string_lossy().into_owned();
        }
        left
    })
    .flatten();
    let _ = std::fs::remove_dir_all(left.as_ref().unwrap_or(&staging));
    if left.is_some() {
        settle(key);
    }
}

fn ask_again(key: &str, error: &io::Error) {
    let refused = with_item(key, |item| {
        if item.phase.is_done() {
            return None;
        }
        let target = item.final_path.as_ref()?;
        let name = target.file_name()?.to_string_lossy().into_owned();
        Some((target.parent()?.to_path_buf(), name))
    });
    let Some(Some((fallback, name))) = refused else {
        return;
    };
    let reason = file_failure(error);
    if background() {
        leave_failed(key, reason);
        return;
    }
    report(key);
    let owned = key.to_owned();
    let Some(parked) = park_destination(Destination {
        accept: Box::new(move |target, answered| place_again(&owned, reason, target, answered)),
        fallback,
        name,
        message: Some(refusal(reason)),
    }) else {
        return;
    };
    crate::counted::main_queue::later_under(crate::counted::token(), Duration::ZERO, move || {
        give_destination(parked, None, true);
    });
}

fn refusal(reason: Option<DownloadFailureReason>) -> &'static str {
    use DownloadFailureReason::*;
    match reason {
        Some(AccessDenied) => "Ardia isn't allowed to save here. Choose another place.",
        Some(DiskFull) => "The disk is full. Choose another place for the download.",
        Some(PathTooLong) => "The download's name is too long. Choose a shorter one.",
        _ => "The download couldn't be saved here. Choose another place.",
    }
}

fn place_again(
    key: &str,
    reason: Option<DownloadFailureReason>,
    target: Option<PathBuf>,
    answered: bool,
) {
    if with_item(key, |item| item.phase.is_done()).unwrap_or(true) {
        return;
    }
    match target {
        Some(target) => {
            with_item(key, |item| {
                item.replaces = identity(&target);
                item.final_path = Some(target);
            });
            settle(key);
        }
        None if answered => command("cancel", key),
        None => leave_failed(key, reason),
    }
}

pub(super) fn did_fail(download: &AnyObject, error: &AnyObject, resume: Option<&AnyObject>) {
    let Some(key) = key_of(download) else {
        return;
    };
    detach(&key);
    let domain: Retained<NSString> = unsafe { msg_send![error, domain] };
    let code: isize = unsafe { msg_send![error, code] };
    let (drop, resume_now) = with_item(&key, |item| match item.phase {
        Phase::Pausing | Phase::Paused => {
            if let Some(resume) = resume {
                item.resume_data = Some(resume.retain());
            }
            item.phase = Phase::Paused;
            (false, std::mem::take(&mut item.resume_queued))
        }
        Phase::Finished | Phase::Failed(_) | Phase::Cancelled => (false, false),
        Phase::Running | Phase::Resuming => {
            item.phase = failure_phase(&domain.to_string(), code);
            (true, false)
        }
    })
    .unwrap_or((false, false));
    if drop {
        drop_staging(&key);
    }
    report(&key);
    if resume_now {
        command("resume", &key);
    }
}

pub fn command(action: &str, id: &str) {
    let Some(phase) = with_item(id, |item| item.phase) else {
        return;
    };
    match action {
        "cancel" => {
            if phase.is_done() {
                return;
            }
            let download = with_item(id, |item| {
                item.phase = Phase::Cancelled;
                item.resume_data = None;
                item.download.clone()
            })
            .flatten();
            detach(id);
            report(id);
            match download {
                Some(download) => {
                    let key = id.to_owned();
                    let block = RcBlock::new(move |_: *mut AnyObject| {
                        let key = key.clone();
                        drop_staging(&key);
                    });
                    unsafe {
                        let _: () = msg_send![&*download, cancel: &*block];
                    }
                }
                None => drop_staging(id),
            }
        }
        "pause" => {
            if phase != Phase::Running {
                return;
            }
            let Some(download) = with_item(id, |item| item.download.clone()).flatten() else {
                return;
            };
            with_item(id, |item| item.phase = Phase::Pausing);
            report(id);
            let key = id.to_owned();
            let paused_download = download.clone();
            let carried = crate::counted::carried();
            let block = RcBlock::new(move |data: *mut AnyObject| {
                let _counting = carried.enter();
                let settled = with_item(&key, |item| {
                    let ours = item
                        .download
                        .as_deref()
                        .is_some_and(|d| same(d, &paused_download));
                    let settled = pause_settled(item.phase, ours, item.resume_queued);
                    if settled.keeps_resume_data
                        && !data.is_null()
                        && (settled.paused || item.resume_data.is_none())
                    {
                        item.resume_data = unsafe { Retained::retain(data) };
                    }
                    if settled.paused {
                        item.phase = Phase::Paused;
                    }
                    if settled.resume {
                        item.resume_queued = false;
                    }
                    settled
                });
                let Some(settled) = settled else {
                    return;
                };
                if settled.detach {
                    detach(&key);
                }
                if settled.paused {
                    report(&key);
                }
                if settled.resume {
                    command("resume", &key);
                }
            });
            unsafe {
                let _: () = msg_send![&*download, cancel: &*block];
            }
        }
        "resume" => {
            match resume_step(phase) {
                ResumeStep::Now => {}
                ResumeStep::AfterPause => {
                    with_item(id, |item| item.resume_queued = true);
                    ardia_telemetry::counts::count("webkit_download_resumes_queued");
                    return;
                }
                ResumeStep::Ignore => return,
            }
            let Some((data, web, url, profile, private)) = with_item(id, |item| {
                (
                    item.resume_data.take(),
                    item.web.as_ref().and_then(Weak::load),
                    item.url.clone(),
                    item.profile.clone(),
                    item.private,
                )
            }) else {
                return;
            };
            let source = resume_source(data.is_some(), &url);
            let host = web.or_else(|| resume_host(&profile, private));
            let (Some(source), Some(host)) = (source, host) else {
                with_item(id, |item| item.phase = Phase::Failed(None));
                drop_staging(id);
                report(id);
                return;
            };
            with_item(id, |item| item.phase = Phase::Resuming);
            let key = id.to_owned();
            let restarted = matches!(source, ResumeSource::Restart(_));
            let carried = crate::counted::carried();
            let block = RcBlock::new(move |download: *mut AnyObject| {
                let _counting = carried.enter();
                let Some(download) = (unsafe { download.as_ref() }) else {
                    return;
                };
                let resuming =
                    with_item(&key, |item| item.phase == Phase::Resuming).unwrap_or(false);
                if !resuming {
                    unsafe {
                        let _: () = msg_send![download, cancel: std::ptr::null::<AnyObject>()];
                    }
                    return;
                }
                with_item(&key, |item| {
                    item.phase = Phase::Running;
                    if restarted {
                        item.received = 0;
                    }
                    item.sampled_at = Instant::now();
                    item.sampled_bytes = item.received;
                });
                attach(&key, download);
                report(&key);
            });
            match (source, data) {
                (ResumeSource::ResumeData, Some(data)) => unsafe {
                    let _: () = msg_send![&*host, resumeDownloadFromResumeData: &*data, completionHandler: &*block];
                },
                (ResumeSource::Restart(url), _) => {
                    let Some(target) = NSURL::URLWithString(&NSString::from_str(&url)) else {
                        with_item(id, |item| item.phase = Phase::Failed(None));
                        drop_staging(id);
                        report(id);
                        return;
                    };
                    let request = objc2_foundation::NSURLRequest::requestWithURL(&target);
                    unsafe {
                        let _: () = msg_send![&*host, startDownloadUsingRequest: &*request, completionHandler: &*block];
                    }
                }
                (ResumeSource::ResumeData, None) => {}
            }
        }
        _ => {}
    }
}
