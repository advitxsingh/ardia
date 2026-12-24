use super::*;

pub(super) fn queue_step(tab: TabId, web: &Retained<WKWebView>, ticket: u64, step: Step) {
    let target = Weak::from_retained(web);
    begin_step(
        ticket,
        step,
        move || target.load().map(|web| OpeningPage { tab, web }),
        |run| crate::content_rules::when_ready(1.0, run),
        note_step,
    );
}

fn delegate_ticket(delegate: &PageDelegate) -> Option<(TabId, Retained<WKWebView>, u64)> {
    let tab = delegate.ivars().tab.borrow().clone();
    let armed = tab
        .zip(delegate.web())
        .map(|(tab, web)| (tab, web, delegate.ivars().first_load.arm()));
    if armed.is_none() {
        ardia_telemetry::counts::count("webkit_navigations_dropped_after_close");
    }
    armed
}

pub(super) fn queue_delegate_load(delegate: &PageDelegate, url: String) {
    if let Some((tab, web, ticket)) = delegate_ticket(delegate) {
        queue_navigation(tab, &web, ticket, url);
    }
}

pub(super) fn queue_delegate_step(delegate: &PageDelegate, step: Step) {
    if let Some((tab, web, ticket)) = delegate_ticket(delegate) {
        queue_step(tab, &web, ticket, step);
    }
}

impl StepTarget for OpeningPage {
    fn step(&self, step: Step) {
        let Some(delegate) = delegate_of(&self.tab) else {
            return;
        };
        let list = unsafe { self.web.backForwardList() };
        let back = unsafe { list.backItem() }.map(|item| item_url(&item));
        let forward = unsafe { list.forwardItem() }.map(|item| item_url(&item));
        let shown = Some(current_url(&self.web));
        let (sent, asked) = unsafe {
            match step {
                Step::Back | Step::Forward if kept_address(&self.web).is_some() => {
                    let item = beside_kept_page(&self.web, if step == Step::Back { -1 } else { 1 });
                    let sent = item
                        .as_deref()
                        .and_then(|item| self.web.goToBackForwardListItem(item));
                    (sent, item.map(|item| item_url(&item)))
                }
                Step::Back => (self.web.goBack(), back),
                Step::Forward => (self.web.goForward(), forward),
                Step::Reload { from_origin } => match take_error_reload(&delegate) {
                    Some(url) => (start_loading(&self.web, &url), Some(url)),
                    None if from_origin => (self.web.reloadFromOrigin(), shown),
                    None => (self.web.reload(), shown),
                },
                Step::LeaveError if self.web.canGoBack() => (self.web.goBack(), back),
                Step::LeaveError => {
                    leave_error(&delegate);
                    (start_loading(&self.web, "about:blank"), None)
                }
                Step::ProceedThroughError => match take_proceed(&delegate) {
                    Some(url) => (start_loading(&self.web, &url), Some(url)),
                    None => (None, None),
                },
            }
        };
        note_asked(&delegate, asked.filter(|_| sent.is_some()));
        note_sent(&delegate, sent);
    }
}

pub(super) fn item_url(item: &objc2_web_kit::WKBackForwardListItem) -> String {
    unsafe { item.URL() }
        .absoluteString()
        .map(|url| url.to_string())
        .unwrap_or_default()
}

pub(super) fn note_asked(delegate: &PageDelegate, url: Option<String>) {
    if let Some(url) = url.filter(|url| !url.is_empty()) {
        delegate.ivars().own_requests.borrow_mut().sent(url);
    }
}

pub(super) fn sent_by_browser(delegate: &PageDelegate, url: &str) -> bool {
    !delegate
        .ivars()
        .own_requests
        .borrow_mut()
        .started_by_page(|sent| same_request(sent, url))
}

pub(super) fn queue_page_decision(delegate: &PageDelegate, settle: PageHold) {
    if delegate.ivars().first_load.waiting() {
        ardia_telemetry::counts::count("webkit_queued_requests_dropped_for_page_navigation");
    }
    let ticket = delegate.ivars().first_load.hold_page(settle);
    let target = Weak::from_retained(&delegate.retain());
    begin_page_navigation(
        ticket,
        move || target.load().map(|delegate| DecidingPage { delegate }),
        |run| crate::content_rules::when_ready(1.0, run),
    );
    if delegate.ivars().first_load.holding_page() {
        ardia_telemetry::counts::count("webkit_page_navigations_held_for_rules");
    }
}

struct DecidingPage {
    delegate: Retained<PageDelegate>,
}

impl PageNavigationTarget for DecidingPage {
    fn owned(&self) -> bool {
        let tab = self.delegate.ivars().tab.borrow().clone();
        tab.and_then(|tab| {
            with_page(&tab, |page| {
                Retained::as_ptr(&page.delegate) == Retained::as_ptr(&self.delegate)
            })
        })
        .unwrap_or(false)
    }

    fn take_held(&self, ticket: u64) -> Option<PageHold> {
        self.delegate.ivars().first_load.take_page(ticket)
    }
}

pub(super) fn delegate_of(tab: &TabId) -> Option<Retained<PageDelegate>> {
    with_page(tab, |page| page.delegate.clone())
}

pub(super) fn note_sent(delegate: &PageDelegate, sent: Option<Retained<WKNavigation>>) {
    if let Some(navigation) = sent {
        delegate
            .ivars()
            .early_stop
            .borrow_mut()
            .sent(navigation.clone());
        delegate
            .ivars()
            .own_navigations
            .borrow_mut()
            .sent(navigation);
        delegate.ivars().history_move.take();
        let kept = delegate.ivars().kept_address.take().is_some();
        if delegate.track_stop(StoppedLoad::replaced) || kept {
            delegate.queue_navigation();
        }
    }
}

pub(super) fn stop_load(delegate: &PageDelegate, web: &WKWebView) {
    let arriving = arrival_kept(web);
    if kept_address(web).is_some() && !arriving {
        return;
    }
    let was_loading = still_loading(web);
    delegate.track_stop(StoppedLoad::stop_pressed);
    unsafe { web.stopLoading() };
    let loading = still_loading(web);
    if !delegate.track_stop(|load| load.stop_sent(loading)) {
        if was_loading && !loading && !arriving {
            repair_list(delegate, web, false);
        }
        return;
    }
    ardia_telemetry::counts::count("webkit_stopped_redirects_ended_by_ardia");
    if delegate.ivars().site_data_navigation.take().is_some() {
        delegate.emit(WebKitEvent::PendingLoadEnded);
    }
    reveal_initial_page(web);
    emit_security(delegate);
    delegate.queue_navigation();
}

const ANSWERS_UNTIL_SETTLED: u8 = 3;

pub(super) fn note_history_move(delegate: &PageDelegate, action: &WKNavigationAction) {
    if unsafe { action.navigationType() } == WKNavigationType::BackForward {
        let asked = main_frame_navigation(action)
            .and_then(|asked| unsafe { Retained::retain(asked.cast_mut()) });
        delegate.ivars().history_move.replace(asked);
    }
}

pub(super) fn take_history_move(
    delegate: &PageDelegate,
    navigation: Option<&WKNavigation>,
) -> bool {
    let mut asked = delegate.ivars().history_move.borrow_mut();
    asked
        .take_if(|asked| navigation.is_some_and(|ended| std::ptr::eq(&**asked, ended)))
        .is_some()
}

pub(super) fn repair_list(delegate: &PageDelegate, web: &WKWebView, arrived: bool) {
    let refusable = [sel!(mainFrameNavigation), sel!(_mainFrameNavigation)]
        .into_iter()
        .any(|name| WKNavigationAction::class().responds_to(name));
    let shown = current_url(web);
    let target = unsafe { web.backForwardList().currentItem() }
        .filter(|listed| refusable && item_url(listed) != shown)
        .and_then(|listed| match arrived {
            true => beside_kept_page(web, 0).filter(|item| item_url(item) == shown),
            false => Some(listed),
        });
    let Some((url, item)) = shown_address(web).zip(target) else {
        return;
    };
    let kept = KeptAddress { url, arrived };
    delegate.ivars().kept_address.replace(Some(kept));
    let Some(sent) = (unsafe { web.goToBackForwardListItem(&item) }) else {
        delegate.ivars().kept_address.take();
        return;
    };
    let repair = (sent.clone(), Retained::as_ptr(&item) as usize);
    delegate.ivars().list_repair.replace(Some(repair));
    end_list_repair_after(ANSWERS_UNTIL_SETTLED, delegate.retain(), sent);
}

pub(super) fn repair_named_by(
    delegate: &PageDelegate,
    action: &WKNavigationAction,
) -> Option<usize> {
    let repair = delegate.ivars().list_repair.borrow();
    let (sent, item) = repair.as_ref()?;
    (main_frame_navigation(action)? == Retained::as_ptr(sent)).then_some(*item)
}

fn end_list_repair_after(
    answers: u8,
    delegate: Retained<PageDelegate>,
    repair: Retained<WKNavigation>,
) {
    let Some(tab) = delegate.ivars().tab.borrow().clone() else {
        return;
    };
    let answered = Box::new(move |_: Option<serde_json::Value>| {
        let latest = delegate.ivars().list_repair.borrow().clone();
        let ours = latest.is_some_and(|(latest, _)| std::ptr::eq(&*latest, &*repair));
        if !ours || delegate.ivars().kept_address.borrow().is_none() {
            return;
        }
        if answers > 1 {
            return end_list_repair_after(answers - 1, delegate, repair);
        }
        delegate.ivars().kept_address.take();
        delegate.queue_navigation();
    });
    crate::services::run(&tab, None, "", Some(answered));
}

pub(super) fn can_step(web: &WKWebView, by: isize) -> bool {
    if kept_address(web).is_some() {
        beside_kept_page(web, by).is_some()
    } else if by < 0 {
        unsafe { web.canGoBack() }
    } else {
        unsafe { web.canGoForward() }
    }
}

fn beside_kept_page(
    web: &WKWebView,
    by: isize,
) -> Option<Retained<objc2_web_kit::WKBackForwardListItem>> {
    let kept = current_url(web);
    let list = unsafe { web.backForwardList() };
    let reach = unsafe { list.backList().count().max(list.forwardList().count()) } as isize;
    let kept_at = (0..=reach)
        .flat_map(|away| [away, -away])
        .find(|at| unsafe { list.itemAtIndex(*at) }.is_some_and(|item| item_url(&item) == kept));
    unsafe { list.itemAtIndex(kept_at.unwrap_or(0) + by) }
}

pub(super) fn note_restoring(delegate: &PageDelegate) {
    delegate.ivars().own_navigations.borrow_mut().restoring();
    delegate.ivars().early_stop.borrow_mut().restoring();
}

pub(super) const PROGRESS_BEFORE_START: f64 = 0.1;

pub(super) fn hold_stop_until_start(delegate: &PageDelegate, web: &WKWebView) -> bool {
    let start_pending =
        still_loading(web) && unsafe { web.estimatedProgress() } <= PROGRESS_BEFORE_START;
    delegate.ivars().early_stop.borrow_mut().hold(start_pending)
}

pub(super) fn refuse_stopped_load(delegate: &PageDelegate, action: &WKNavigationAction) -> bool {
    main_frame_navigation(action).is_some_and(|asked| {
        delegate
            .ivars()
            .early_stop
            .borrow_mut()
            .refuse(|sent| Retained::as_ptr(sent) == asked)
    })
}

pub(super) fn pass_on_held_stop(
    delegate: &PageDelegate,
    web: &WKWebView,
    navigation: Option<&WKNavigation>,
    by: StartedBy,
) {
    let stopped = delegate
        .ivars()
        .early_stop
        .borrow_mut()
        .started(by, |sent| {
            navigation.is_some_and(|started| std::ptr::eq(&**sent, started))
        });
    if stopped {
        stop_load(delegate, web);
    }
}

pub(super) fn drop_waiting_for_page_navigation(
    delegate: &PageDelegate,
    navigation: Option<&WKNavigation>,
) -> StartedBy {
    let Some(navigation) = navigation else {
        return StartedBy::Ardia;
    };
    let by = delegate
        .ivars()
        .own_navigations
        .borrow_mut()
        .started(|sent| std::ptr::eq(&**sent, navigation));
    if by == StartedBy::Page && delegate.ivars().first_load.waiting() {
        delegate.ivars().first_load.drop_own();
        ardia_telemetry::counts::count("webkit_queued_requests_dropped_for_page_navigation");
    }
    by
}

fn note_step(outcome: FirstLoadOutcome) {
    match outcome {
        FirstLoadOutcome::Closed => {
            ardia_telemetry::counts::count("webkit_history_steps_dropped_after_close");
        }
        FirstLoadOutcome::Superseded => {
            ardia_telemetry::counts::count("webkit_history_steps_superseded_while_waiting");
        }
        FirstLoadOutcome::Restored
        | FirstLoadOutcome::RestoreFellBack
        | FirstLoadOutcome::HistoryCleared
        | FirstLoadOutcome::Loaded => {}
    }
}
