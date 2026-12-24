use super::*;

impl PageDelegate {
    pub(super) fn open_window(
        &self,
        _web: &WKWebView,
        configuration: &WKWebViewConfiguration,
        action: &WKNavigationAction,
        features: &WKWindowFeatures,
    ) -> Option<Retained<WKWebView>> {
        let flags = unsafe { action.modifierFlags() };
        let sized = unsafe { features.width().is_some() || features.height().is_some() };
        let chosen = disposition(
            flags.contains(NSEventModifierFlags::Command),
            flags.contains(NSEventModifierFlags::Shift),
            unsafe { action.buttonNumber() } == 2,
            sized,
        );
        let url = unsafe { action.request() }
            .URL()
            .and_then(|u| u.absoluteString())
            .map(|s| s.to_string())
            .unwrap_or_default();
        if popup_blocked(chosen, user_initiated(action)) && !popups_allowed(self, _web) {
            block_popup(self, _web, url, chosen == Disposition::Background);
            return None;
        }
        self.spawn_popup(configuration, url, chosen)
    }

    fn spawn_popup(
        &self,
        configuration: &WKWebViewConfiguration,
        url: String,
        chosen: Disposition,
    ) -> Option<Retained<WKWebView>> {
        let mtm = MainThreadMarker::new()?;
        let profile = self.ivars().profile.borrow().clone();
        let (held, web) = hold_popup(mtm, configuration, &profile)?;
        self.emit(WebKitEvent::OpenPopup {
            held,
            url,
            background: chosen == Disposition::Background,
        });
        Some(web)
    }

    pub(super) fn open_window_later(
        &self,
        web: &WKWebView,
        configuration: &WKWebViewConfiguration,
        action: &WKNavigationAction,
        features: &WKWindowFeatures,
        handler: RcBlock<dyn Fn(*mut WKWebView)>,
    ) {
        let reply = crate::answer::Answer::new(None, move |made: Option<Retained<WKWebView>>| {
            let pointer = made
                .as_ref()
                .map_or(std::ptr::null_mut(), |web| Retained::as_ptr(web).cast_mut());
            handler.call((pointer,));
        });
        let flags = unsafe { action.modifierFlags() };
        let sized = unsafe { features.width().is_some() || features.height().is_some() };
        let chosen = disposition(
            flags.contains(NSEventModifierFlags::Command),
            flags.contains(NSEventModifierFlags::Shift),
            unsafe { action.buttonNumber() } == 2,
            sized,
        );
        let url = unsafe { action.request() }
            .URL()
            .and_then(|u| u.absoluteString())
            .map(|s| s.to_string())
            .unwrap_or_default();
        if !popup_blocked(chosen, user_initiated(action)) {
            return reply.give(self.spawn_popup(configuration, url, chosen));
        }
        let Some(origin) = popup_origin(web) else {
            block_popup(self, web, url, chosen == Disposition::Background);
            return reply.give(None);
        };
        let Some(coordinator) = crate::host::coordinator() else {
            if popups_allowed(self, web) {
                return reply.give(self.spawn_popup(configuration, url, chosen));
            }
            block_popup(self, web, url, chosen == Disposition::Background);
            return reply.give(None);
        };
        let profile = self.ivars().profile.borrow().clone();
        let id = NEXT_HELD.with(|next| {
            next.set(next.get() + 1);
            next.get()
        });
        DECIDING.with(|deciding| {
            deciding.borrow_mut().insert(
                id,
                PopupDecision {
                    delegate: self.retain(),
                    web: web.retain(),
                    configuration: configuration.retain(),
                    url,
                    chosen,
                    answer: reply,
                },
            )
        });
        coordinator.load_answers(
            profile.clone(),
            origin.clone(),
            Box::new(move || finish_popup_decision(id, &profile, &origin)),
        );
    }
}

pub(super) fn answer_popup_decisions_of(delegate: &PageDelegate) {
    let pending: Vec<PopupDecision> = DECIDING.with(|deciding| {
        let mut deciding = deciding.borrow_mut();
        let ids: Vec<u64> = deciding
            .iter()
            .filter(|(_, decision)| std::ptr::eq(&*decision.delegate, delegate))
            .map(|(id, _)| *id)
            .collect();
        ids.iter().filter_map(|id| deciding.remove(id)).collect()
    });
    for decision in pending {
        decision.answer.give(None);
    }
}

pub fn popup_decisions_waiting() -> usize {
    DECIDING.with(|deciding| deciding.borrow().len())
}

fn finish_popup_decision(id: u64, profile: &str, origin: &str) {
    let Some(decision) = DECIDING.with(|deciding| deciding.borrow_mut().remove(&id)) else {
        return;
    };
    let live = PAGES.with(|pages| {
        pages.borrow().values().any(|page| {
            Retained::as_ptr(&page.web) == Retained::as_ptr(&decision.web)
                && Retained::as_ptr(&page.delegate) == Retained::as_ptr(&decision.delegate)
        })
    });
    let made = if !live {
        None
    } else if crate::site_answers::answer(profile, origin, crate::site_answers::POPUPS)
        == Some(true)
    {
        decision
            .delegate
            .spawn_popup(&decision.configuration, decision.url, decision.chosen)
    } else {
        block_popup(
            &decision.delegate,
            &decision.web,
            decision.url,
            decision.chosen == Disposition::Background,
        );
        None
    };
    decision.answer.give(made);
}

pub(super) fn decide_navigation(
    delegate: &PageDelegate,
    web: &WKWebView,
    action: &WKNavigationAction,
    preferences: &WKWebpagePreferences,
    handler: &block2::DynBlock<dyn Fn(WKNavigationActionPolicy, NonNull<WKWebpagePreferences>)>,
) {
    if refuse_stopped_load(delegate, action) {
        if let Some(url) = main_frame_url(action) {
            sent_by_browser(delegate, &url);
        }
        handler.call((WKNavigationActionPolicy::Cancel, NonNull::from(preferences)));
        if still_loading(web) {
            stop_load(delegate, web);
        } else if unsafe { action.navigationType() } != WKNavigationType::BackForward {
            repair_list(delegate, web, shown_address(web));
        }
        if kept_address(web).is_none() {
            send_kept_load(delegate);
        }
        return;
    }
    let repair = repair_named_by(delegate, action);
    if repair == Some(current_item(web))
        && unsafe { action.navigationType() } == WKNavigationType::BackForward
    {
        handler.call((WKNavigationActionPolicy::Cancel, NonNull::from(preferences)));
        send_kept_load(delegate);
        return;
    }
    let mut interrupted = None;
    if repair.is_some() {
        delegate.ivars().list_repair.take();
        interrupted = delegate.ivars().kept_address.take();
    }
    let bound = delegate.ivars().tab.borrow().is_some();
    if let Some(url) = main_frame_url(action)
        && parks_until_adopted(&url, bound)
    {
        delegate
            .ivars()
            .held_decisions
            .borrow_mut()
            .push(HeldDecision {
                action: action.retain(),
                preferences: preferences.retain(),
                handler: Some(handler.copy()),
            });
        return;
    }
    let policy = if load_kept(delegate) && main_frame_url(action).is_some() {
        WKNavigationActionPolicy::Cancel
    } else {
        delegate.policy_for(web, action, preferences)
    };
    let Some(url) = main_frame_url(action).filter(|_| policy == WKNavigationActionPolicy::Allow)
    else {
        handler.call((policy, NonNull::from(preferences)));
        if repair.is_some() && (interrupted.is_some() || !still_loading(web)) {
            repair_list(delegate, web, interrupted.or_else(|| shown_address(web)));
        }
        if repair.is_some() && kept_address(web).is_none() {
            send_kept_load(delegate);
        }
        return;
    };
    let owner = delegate
        .ivars()
        .tab
        .borrow()
        .clone()
        .map(|tab| crate::site_gate::Owner {
            tab,
            generation: delegate.ivars().generation.get(),
        });
    let current = unsafe { web.backForwardList().currentItem() }
        .and_then(|item| unsafe { item.URL() }.absoluteString())
        .map(|s| s.to_string());
    let block = handler.copy();
    let kept = preferences.retain();
    let answer = crate::answer::Answer::new(WKNavigationActionPolicy::Cancel, move |policy| {
        block.call((policy, NonNull::from(&*kept)))
    });
    let profile = delegate.ivars().profile.borrow().clone();
    if crate::site_gate::gate_origin(&profile, &url, current.as_deref()).is_some() {
        delegate.ivars().site_data_navigation.take();
    }
    let allow_now = !waits_for_rules(&url) || sent_by_browser(delegate, &url);
    let settle = settle_page_decision(
        PageDecision {
            web: Weak::from_retained(&web.retain()),
            preferences: preferences.retain(),
            profile,
            url,
            current,
            owner,
        },
        answer,
    );
    if allow_now {
        settle(FirstLoadOutcome::Loaded);
    } else {
        queue_page_decision(delegate, settle);
    }
}

struct PageDecision {
    web: Weak<WKWebView>,
    preferences: Retained<WKWebpagePreferences>,
    profile: String,
    url: String,
    current: Option<String>,
    owner: Option<crate::site_gate::Owner>,
}

fn settle_page_decision(
    decision: PageDecision,
    answer: crate::answer::Answer<WKNavigationActionPolicy>,
) -> PageHold {
    Box::new(move |outcome| {
        note_page_decision(outcome);
        let web = decision.web.load();
        let (FirstLoadOutcome::Loaded, Some(web)) = (outcome, web) else {
            return answer.give(WKNavigationActionPolicy::Cancel);
        };
        let PageDecision {
            preferences,
            profile,
            url,
            current,
            owner,
            ..
        } = decision;
        let gated = crate::site_gate::gated_host(&url).is_some();
        let gate_url = url.clone();
        let gate_profile = profile.clone();
        let decided: Box<dyn FnOnce()> = Box::new(move || {
            let proceed: crate::site_gate::Proceed = Box::new(move || {
                answer.give(WKNavigationActionPolicy::Allow);
            });
            if !gated {
                return proceed();
            }
            if let Err(proceed) =
                crate::site_gate::hold(&gate_profile, &gate_url, current.as_deref(), owner, proceed)
            {
                proceed();
            }
        });
        crate::site_settings::apply(&web, &preferences, &profile, &url, decided);
    })
}

fn note_page_decision(outcome: FirstLoadOutcome) {
    match outcome {
        FirstLoadOutcome::Closed => {
            ardia_telemetry::counts::count("webkit_page_navigations_dropped_after_close");
        }
        FirstLoadOutcome::Superseded => {
            ardia_telemetry::counts::count("webkit_page_navigations_superseded_while_waiting");
        }
        FirstLoadOutcome::Restored
        | FirstLoadOutcome::RestoreFellBack
        | FirstLoadOutcome::HistoryCleared
        | FirstLoadOutcome::Loaded => {}
    }
}

const PERMISSION_GRANT: isize = 1;
pub(super) const PERMISSION_DENY: isize = 2;

fn security_site(origin: &AnyObject) -> Option<String> {
    unsafe {
        let protocol: Retained<NSString> = msg_send![origin, protocol];
        let host: Retained<NSString> = msg_send![origin, host];
        let port: isize = msg_send![origin, port];
        crate::permissions::site_of(&protocol.to_string(), &host.to_string(), port)
    }
}

pub(super) fn ask_capture(
    delegate: &PageDelegate,
    origin: &AnyObject,
    kinds: Vec<String>,
    handler: RcBlock<dyn Fn(isize)>,
) {
    let tab = delegate.ivars().tab.borrow().clone();
    let (Some(tab), Some(site)) = (tab, security_site(origin)) else {
        handler.call((PERMISSION_DENY,));
        return;
    };
    let profile = delegate.ivars().profile.borrow().clone();
    let answer = crate::answer::Answer::new(false, move |allowed: bool| {
        handler.call((if allowed {
            PERMISSION_GRANT
        } else {
            PERMISSION_DENY
        },));
    });
    crate::permissions::request(
        &tab,
        &profile,
        &site,
        kinds,
        Box::new(move |allowed| answer.give(allowed)),
    );
}

pub(super) fn ask_display(
    delegate: &PageDelegate,
    web: &WKWebView,
    origin: &AnyObject,
    handler: RcBlock<dyn Fn(isize)>,
) {
    let deny = crate::permissions::DISPLAY_DENY;
    let (Some(tab), Some(coordinator)) = (
        delegate.ivars().tab.borrow().clone(),
        crate::host::coordinator(),
    ) else {
        handler.call((deny,));
        return;
    };
    let answer = crate::answer::Answer::new(deny, move |decision| handler.call((decision,)));
    if crate::permissions::hold_display(&tab, Box::new(move |decision| answer.give(decision)))
        .is_err()
    {
        return;
    }
    crate::telemetry::note_webkit_count("screenShareRequest");
    let frame_origin = security_site(origin).unwrap_or_default();
    let page_origin =
        crate::site_settings::origin_of(&current_url(web)).unwrap_or_else(|| frame_origin.clone());
    coordinator.display(tab, page_origin, frame_origin);
}

pub(super) fn drop_capture_requests(tab: &TabId) {
    let mut ids = crate::permissions::drop_tab(tab);
    let asks = crate::host::current()
        .map(|h| h.forget_asks(tab))
        .unwrap_or_default();
    if !asks.is_empty() {
        ardia_telemetry::counts::add("webkit_notification_asks_dropped", asks.len() as u64);
    }
    ids.extend(asks);
    if let Some(coordinator) = crate::host::coordinator() {
        let tab = tab.clone();
        coordinator.drop_capture(tab, ids);
    }
}

pub(super) fn responds(web: &WKWebView, selector: Sel) -> bool {
    unsafe { msg_send![web, respondsToSelector: selector] }
}

pub(super) fn background() -> bool {
    std::env::var("ARDIA_BACKGROUND").is_ok_and(|v| !v.is_empty() && v != "0")
}

pub(super) fn user_initiated(action: &WKNavigationAction) -> bool {
    let spi: bool = unsafe { msg_send![action, respondsToSelector: sel!(_isUserInitiated)] };
    if spi {
        unsafe { msg_send![action, _isUserInitiated] }
    } else {
        (unsafe { action.navigationType() }) == WKNavigationType::LinkActivated
    }
}

pub(super) fn page_delegate(web: &WKWebView) -> Option<Retained<PageDelegate>> {
    unsafe { web.navigationDelegate() }.and_then(|delegate| delegate.downcast().ok())
}

fn load_dropped(web: &WKWebView) -> bool {
    page_delegate(web).is_some_and(|delegate| delegate.ivars().stopped_load.get().dropped())
}

pub(super) fn kept_address(web: &WKWebView) -> Option<Retained<NSURL>> {
    page_delegate(web)?.ivars().kept_address.borrow().clone()
}

pub fn still_loading(web: &WKWebView) -> bool {
    kept_address(web).is_none() && !load_dropped(web) && unsafe { web.isLoading() }
}

pub fn tab_loading(web: &WKWebView) -> bool {
    page_delegate(web).is_some_and(|delegate| load_kept(&delegate)) || still_loading(web)
}

fn listed_address(web: &WKWebView) -> Option<Retained<NSURL>> {
    unsafe { web.backForwardList().currentItem().map(|item| item.URL()) }
}

fn committed_address(web: &WKWebView) -> Option<Retained<NSURL>> {
    if let Some(kept) = kept_address(web) {
        return Some(kept);
    }
    if !load_dropped(web) {
        return listed_address(web);
    }
    document_address(web)
}

fn document_address(web: &WKWebView) -> Option<Retained<NSURL>> {
    if !responds(web, sel!(_committedURL)) {
        return None;
    }
    unsafe { msg_send![web, _committedURL] }
}

pub(super) fn list_left_page(web: &WKWebView) -> bool {
    document_address(web)
        .zip(listed_address(web))
        .is_some_and(|(shown, listed)| shown.absoluteString() != listed.absoluteString())
}

fn next_url(web: &WKWebView) -> Option<String> {
    let delegate = page_delegate(web).filter(|delegate| load_kept(delegate))?;
    let kept = delegate.ivars().kept_load.borrow();
    let next = kept.as_ref()?.next.as_ref()?.absoluteString()?;
    Some(next.to_string())
}

pub fn shown_address(web: &WKWebView) -> Option<Retained<NSURL>> {
    if load_dropped(web) || kept_address(web).is_some() {
        return committed_address(web).or_else(|| listed_address(web));
    }
    unsafe { web.URL() }
}

pub fn current_url(web: &WKWebView) -> String {
    shown_address(web)
        .or_else(|| listed_address(web))
        .and_then(|u| u.absoluteString())
        .map(|s| s.to_string())
        .unwrap_or_default()
}

fn theme_hex(web: &WKWebView) -> Option<String> {
    unsafe {
        let color: Option<Retained<AnyObject>> = msg_send![web, themeColor];
        let color = color?;
        let space: Retained<AnyObject> = msg_send![objc2::class!(NSColorSpace), sRGBColorSpace];
        let rgb: Option<Retained<AnyObject>> = msg_send![&*color, colorUsingColorSpace: &*space];
        let rgb = rgb?;
        let r: f64 = msg_send![&*rgb, redComponent];
        let g: f64 = msg_send![&*rgb, greenComponent];
        let b: f64 = msg_send![&*rgb, blueComponent];
        Some(hex_color(r, g, b))
    }
}

pub(super) fn committed_url(web: &WKWebView) -> String {
    committed_address(web)
        .and_then(|url| url.absoluteString())
        .map(|url| url.to_string())
        .unwrap_or_default()
}

pub(super) fn snapshot(web: &WKWebView) -> WebKitNavigation {
    unsafe {
        WebKitNavigation {
            url: next_url(web).unwrap_or_else(|| current_url(web)),
            committed_url: committed_url(web),
            title: web.title().map(|t| t.to_string()).unwrap_or_default(),
            can_go_back: can_step(web, -1),
            can_go_forward: can_step(web, 1),
            loading: tab_loading(web),
            theme_color: theme_hex(web),
        }
    }
}

fn main_frame_url(action: &WKNavigationAction) -> Option<String> {
    let main = unsafe { action.targetFrame() }.is_some_and(|f| unsafe { f.isMainFrame() });
    if !main {
        return None;
    }
    unsafe { action.request() }
        .URL()
        .and_then(|u| u.absoluteString())
        .map(|s| s.to_string())
}
