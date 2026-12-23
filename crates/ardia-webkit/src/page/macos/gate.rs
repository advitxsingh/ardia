use objc2_web_kit::WKBackForwardListItem;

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
                Step::Back | Step::Forward if delegate.address_kept().is_some() => {
                    let by = if step == Step::Back { -1 } else { 1 };
                    let item = beside_kept_page(&delegate, &self.web, by);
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

pub(super) fn item_url(item: &WKBackForwardListItem) -> String {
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
            .own_navigations
            .borrow_mut()
            .sent(navigation);
        delegate.end_list_repair();
    }
}

pub(super) fn stop_loading(delegate: &PageDelegate, web: &WKWebView) {
    if delegate.address_kept().is_some() {
        return;
    }
    let was_loading = unsafe { web.isLoading() };
    unsafe { web.stopLoading() };
    let refusable: bool = unsafe {
        msg_send![WKNavigationAction::class(), instancesRespondToSelector: sel!(_mainFrameNavigation)]
    };
    if !refusable || !was_loading || unsafe { web.isLoading() } {
        return;
    }
    let shown = current_url(web);
    let Some(item) =
        unsafe { web.backForwardList().currentItem() }.filter(|item| item_url(item) != shown)
    else {
        return;
    };
    delegate.ivars().address_kept.replace(Some(shown));
    let repair = unsafe { web.goToBackForwardListItem(&item) };
    if repair.is_none() {
        delegate.end_list_repair();
    }
    delegate.ivars().list_repair.replace(repair);
}

pub(super) fn take_list_repair(delegate: &PageDelegate, action: &WKNavigationAction) -> bool {
    let mut repair = delegate.ivars().list_repair.borrow_mut();
    let Some(sent) = repair.as_deref() else {
        return false;
    };
    let asked: Option<Retained<WKNavigation>> = unsafe { msg_send![action, _mainFrameNavigation] };
    let ours = asked.is_some_and(|asked| std::ptr::eq(&*asked, sent));
    if ours {
        repair.take();
    }
    ours
}

pub(super) fn end_list_repair_once_settled(delegate: &PageDelegate) {
    let Some(tab) = delegate.ivars().tab.borrow().clone() else {
        return delegate.end_list_repair();
    };
    let delegate = delegate.retain();
    crate::services::run(
        &tab,
        None,
        "",
        Some(Box::new(move |_| delegate.end_list_repair())),
    );
}

pub(super) fn beside_kept_page(
    delegate: &PageDelegate,
    web: &WKWebView,
    by: isize,
) -> Option<Retained<WKBackForwardListItem>> {
    let kept = delegate.address_kept()?;
    let list = unsafe { web.backForwardList() };
    let reach = unsafe { list.backList().count().max(list.forwardList().count()) } as isize;
    let kept_at = (1..=reach)
        .flat_map(|away| [away, -away])
        .find(|at| unsafe { list.itemAtIndex(*at) }.is_some_and(|item| item_url(&item) == kept));
    unsafe { list.itemAtIndex(kept_at.unwrap_or(0) + by) }
}

pub(super) fn note_restoring(delegate: &PageDelegate) {
    delegate.ivars().own_navigations.borrow_mut().restoring();
}

pub(super) fn drop_waiting_for_page_navigation(
    delegate: &PageDelegate,
    navigation: Option<&WKNavigation>,
) {
    let Some(navigation) = navigation else {
        return;
    };
    let by_page = delegate
        .ivars()
        .own_navigations
        .borrow_mut()
        .started_by_page(|sent| std::ptr::eq(&**sent, navigation));
    if by_page && delegate.ivars().first_load.waiting() {
        delegate.ivars().first_load.drop_own();
        ardia_telemetry::counts::count("webkit_queued_requests_dropped_for_page_navigation");
    }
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
