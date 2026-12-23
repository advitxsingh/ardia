use super::*;

pub(super) struct Segment<'c> {
    pub(super) visits: u64,
    pub(super) top_s: f64,
    pub(super) pick: Option<Ranked<'c>>,
    pub(super) pick_cut: bool,
    pub(super) folder: Option<Ranked<'c>>,
    pub(super) anchored: Option<(Ranked<'c>, &'c SavedRow)>,
}

impl<'c> Segment<'c> {
    pub(super) const EMPTY: Self = Segment {
        visits: 0,
        top_s: f64::NEG_INFINITY,
        pick: None,
        pick_cut: false,
        folder: None,
        anchored: None,
    };

    pub(super) fn offer_without_anchor(
        &mut self,
        ranked: Ranked<'c>,
        index: &'c SuggestionIndex,
        q: &str,
    ) {
        if self
            .anchored
            .is_none_or(|(held, _)| ranked.page_key() < held.page_key())
            && let Some(saved) = saved_without_anchor(index, &ranked.c.url)
            && typed_end(&display_url(&saved.url), q).is_some()
        {
            self.anchored = Some((ranked, saved));
        }
    }

    pub(super) fn completes(&self) -> bool {
        self.pick.is_some() || (self.visits > 0 && self.anchored.is_some())
    }
}

fn saved_without_anchor<'i>(index: &'i SuggestionIndex, url: &str) -> Option<&'i SavedRow> {
    let anchor = plain_fragment(url);
    let page = url
        .strip_suffix(anchor)
        .filter(|page| !anchor.is_empty() && !page.contains('?'))?;
    let exact = with_root_slash(page);
    let saved = |at: &str| index.visits_at.get(at).or_else(|| index.marks_at.get(at));
    saved(&exact).or_else(|| match exact.strip_suffix('/') {
        Some(bare) => saved(bare),
        None => saved(&format!("{exact}/")),
    })
}

pub(super) fn segment_of<'c>(q: &str, c: &'c Candidate) -> Option<(&'c str, Option<usize>, bool)> {
    let typed = typed_end(&c.shown.display, q)?;
    let host_len = path_start(&c.shown.display).unwrap_or(0);
    if let Some(cut) = segment_end(q, c) {
        return Some((c.shown.display.get(host_len..cut)?, Some(cut), true));
    }
    let page_end = c
        .shown
        .display
        .find(['?', '#'])
        .unwrap_or(c.shown.display.len());
    if typed > page_end || c.shown.clipped {
        return None;
    }
    let page = c.shown.display.get(host_len.min(page_end)..page_end)?;
    let page = if page_end < c.shown.display.len() {
        page.strip_suffix('/').unwrap_or(page)
    } else {
        page
    };
    Some((page, None, inline_match(c, q)))
}
