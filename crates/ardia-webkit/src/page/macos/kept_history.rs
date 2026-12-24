use objc2_web_kit::WKBackForwardListItem;

use super::*;

pub(super) struct KeptHistory {
    state: Retained<AnyObject>,
    entries: Vec<Retained<WKBackForwardListItem>>,
    unreached: Option<Retained<WKBackForwardListItem>>,
    next: Option<Retained<WKNavigation>>,
}

fn current(web: &WKWebView) -> Option<Retained<WKBackForwardListItem>> {
    unsafe { web.backForwardList().currentItem() }
}

fn entries(web: &WKWebView) -> Vec<Retained<WKBackForwardListItem>> {
    let list = unsafe { web.backForwardList() };
    let (behind, ahead) = unsafe { (list.backList(), list.forwardList()) };
    behind
        .iter()
        .chain(current(web))
        .chain(ahead.iter())
        .collect()
}

pub(super) fn keep_history(delegate: &PageDelegate, web: &WKWebView) {
    let mut slot = delegate.ivars().kept_history.borrow_mut();
    let entries = entries(web);
    if let Some(kept) = slot.as_ref()
        && kept.unreached == current(web)
        && kept.entries == entries
    {
        return;
    }
    let restorable = responds(web, sel!(_sessionState))
        && responds(web, sel!(_restoreSessionState:andNavigate:));
    *slot = current(web).filter(|_| restorable).and_then(|_| {
        let state: Option<Retained<AnyObject>> = unsafe { msg_send![web, _sessionState] };
        Some(KeptHistory {
            state: state?,
            entries,
            unreached: None,
            next: None,
        })
    });
}

pub(super) fn note_asked_navigation(
    delegate: &PageDelegate,
    web: &WKWebView,
    action: &WKNavigationAction,
) {
    if let Some(kept) = delegate.ivars().kept_history.borrow_mut().as_mut()
        && let Some(asked) = main_frame_navigation(action)
    {
        let moves = unsafe { action.navigationType() } == WKNavigationType::BackForward;
        if moves {
            kept.unreached = current(web);
        }
        kept.next = unsafe { Retained::retain(asked.cast_mut()) }.filter(|_| !moves);
    }
}

pub(super) fn relist_shown_page(
    delegate: &PageDelegate,
    web: &WKWebView,
    navigation: Option<&WKNavigation>,
) {
    let kept = delegate.ivars().kept_history.borrow_mut().take_if(|kept| {
        let asked = kept.next.as_deref().zip(navigation);
        if !asked.is_some_and(|(asked, started)| std::ptr::eq(asked, started)) {
            kept.unreached = kept.unreached.take().and_then(|_| current(web));
            return false;
        }
        kept.unreached.as_ref().is_some_and(|unreached| {
            current(web).as_ref() == Some(unreached) && item_url(unreached) != current_url(web)
        }) && kept.entries == entries(web)
            && known_safety(delegate, |s| s.showing_error) != Some(true)
    });
    if let Some(kept) = kept {
        let _: Option<Retained<WKNavigation>> =
            unsafe { msg_send![web, _restoreSessionState: &*kept.state, andNavigate: false] };
    }
}
