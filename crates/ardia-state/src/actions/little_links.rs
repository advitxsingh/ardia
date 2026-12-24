use super::*;

impl BrowserState {
    pub fn opened_behind_little(&self, window: &WindowId, tab: &str) -> bool {
        self.window(window.as_str())
            .is_some_and(|w| w.kind == WindowKind::LittleArdia)
            && self.tab(tab).is_some_and(|t| t.window_id != *window)
    }
}

impl Tx<'_> {
    pub(super) fn opens_behind_little(&self, w: &BrowserWindow, spec: &NewTab) -> bool {
        let from_its_page = match &spec.opener {
            Some(opener) => self
                .s
                .tabs
                .get(opener)
                .is_some_and(|t| t.window_id == w.id && !t.profile_id.is_incognito()),
            None => spec.by_page,
        };
        w.kind == WindowKind::LittleArdia
            && !w.tab_ids.is_empty()
            && !w.profile_id.is_incognito()
            && from_its_page
    }

    pub(super) fn new_tab_behind_little(
        &mut self,
        w: &BrowserWindow,
        mut spec: NewTab,
    ) -> Result<TabId, ActionError> {
        let asked = spec.profile.take();
        let profile = asked
            .filter(|p| self.s.profiles.contains_key(p))
            .unwrap_or_else(|| w.profile_id.clone());
        let spec = NewTab {
            profile: Some(profile.clone()),
            background: true,
            index: None,
            after: None,
            require_profile: None,
            ..spec
        };
        if let Some(main) = self.s.main_window_for(Some(&profile)).cloned() {
            return self.new_tab(&main, spec);
        }
        let (created, _) = self.open_bare_window(WindowKind::Main, Some(profile), None, false);
        Arc::make_mut(&mut self.s.focus_order).push(created.clone());
        self.out.changes.note(Topics::FOCUS, false);
        let tab = self.new_tab(&created, spec)?;
        self.activate(&tab);
        self.out.window = Some(created);
        Ok(tab)
    }

    pub(super) fn open_pane(
        &mut self,
        window: &WindowId,
        side: SplitSide,
        url: Option<String>,
    ) -> Result<(), ActionError> {
        let w = self.require_window(window)?;
        if w.kind != WindowKind::LittleArdia {
            return self.open_split_pane(window, side, url).map(|_| ());
        }
        let (Some(page), Some(url)) = (w.active_tab().cloned(), url) else {
            return Err(ActionError::Invalid("Little Ardia shows no split"));
        };
        let link = NewTab {
            url: Some(url),
            opener: Some(page),
            ..NewTab::default()
        };
        self.new_tab(window, link).map(|_| ())
    }
}
