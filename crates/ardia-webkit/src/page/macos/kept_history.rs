use objc2_web_kit::WKBackForwardListItem;

use super::*;

pub(super) struct KeptHistory {
    state: Retained<AnyObject>,
    entries: Vec<Retained<WKBackForwardListItem>>,
    shown: Retained<WKBackForwardListItem>,
    leaving: bool,
    next: Option<Retained<WKNavigation>>,
}

fn entries(web: &WKWebView) -> Vec<Retained<WKBackForwardListItem>> {
    let list = unsafe { web.backForwardList() };
    let (behind, ahead) = unsafe { (list.backList(), list.forwardList()) };
    let shown = unsafe { list.currentItem() };
    behind.iter().chain(shown).chain(ahead.iter()).collect()
}

pub(super) fn keep_history(delegate: &PageDelegate, web: &WKWebView) {
    let mut slot = delegate.ivars().kept_history.borrow_mut();
    let entries = entries(web);
    if let Some(kept) = slot.as_mut()
        && std::mem::take(&mut kept.leaving)
        && kept.entries == entries
    {
        return;
    }
    let restorable = responds(web, sel!(_sessionState))
        && responds(web, sel!(_restoreSessionState:andNavigate:));
    let shown = unsafe { web.backForwardList().currentItem() }.filter(|_| restorable);
    *slot = shown.and_then(|shown| {
        let state: Option<Retained<AnyObject>> = unsafe { msg_send![web, _sessionState] };
        Some(KeptHistory {
            state: state?,
            entries,
            shown,
            leaving: false,
            next: None,
        })
    });
}

pub(super) fn note_asked_navigation(delegate: &PageDelegate, action: &WKNavigationAction) {
    if let Some(kept) = delegate.ivars().kept_history.borrow_mut().as_mut()
        && let Some(asked) = main_frame_navigation(action)
    {
        let moves = unsafe { action.navigationType() } == WKNavigationType::BackForward;
        kept.leaving |= moves;
        kept.next = unsafe { Retained::retain(asked.cast_mut()) }.filter(|_| !moves);
    }
}

pub(super) fn relist_shown_page(
    delegate: &PageDelegate,
    web: &WKWebView,
    navigation: Option<&WKNavigation>,
) {
    let kept = delegate.ivars().kept_history.borrow_mut().take_if(|kept| {
        let next = kept.next.as_deref().zip(navigation);
        let current = unsafe { web.backForwardList().currentItem() };
        next.is_some_and(|(next, started)| std::ptr::eq(next, started))
            && kept.leaving
            && current.is_some_and(|current| {
                current != kept.shown && item_url(&current) != current_url(web)
            })
            && kept.entries == entries(web)
            && known_safety(delegate, |s| s.showing_error) != Some(true)
    });
    if let Some(kept) = kept {
        let _: Option<Retained<WKNavigation>> =
            unsafe { msg_send![web, _restoreSessionState: &*kept.state, andNavigate: false] };
    }
}
