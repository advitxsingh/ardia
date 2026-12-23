use std::collections::BTreeMap;

use serde_json::Value;

use crate::user_filters::{UserFilters, encode, url_filter_patterns};

fn by_selector(sites: &BTreeMap<String, Vec<String>>) -> BTreeMap<&str, Vec<&str>> {
    let mut out: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for (host, selectors) in sites {
        for selector in selectors {
            out.entry(selector).or_default().push(host);
        }
    }
    out
}

fn is_under(host: &str, parent: &str) -> bool {
    host.strip_suffix(parent)
        .is_some_and(|rest| rest.is_empty() || rest.ends_with('.'))
}

fn is_entity(host: &str) -> bool {
    host.ends_with(".*")
}

fn hide_rule(selector: &str, host: Option<&str>, unless: &[String]) -> String {
    let pattern = host.map_or_else(
        || ".*".to_owned(),
        |host| url_filter_patterns(&format!("||{host}^")).concat(),
    );
    let mut trigger = serde_json::Map::new();
    trigger.insert("url-filter".into(), pattern.into());
    if host.is_some() || !unless.is_empty() {
        trigger.insert("resource-type".into(), vec!["document"].into());
    }
    if !unless.is_empty() {
        trigger.insert("unless-domain".into(), unless.into());
    }
    encode(&serde_json::json!({
        "action": { "type": "css-display-none", "selector": selector },
        "trigger": Value::Object(trigger),
    }))
}

#[must_use]
pub fn hiding_rules(filters: &UserFilters) -> Vec<String> {
    let shown = by_selector(&filters.unhide);
    let mut out = Vec::new();
    for (selector, hosts) in by_selector(&filters.hide) {
        let exceptions = shown.get(selector).map_or(&[][..], Vec::as_slice);
        if selector.starts_with('{') || exceptions.contains(&"*") {
            continue;
        }
        let kept_in = |parent: Option<&str>| -> Vec<String> {
            exceptions
                .iter()
                .filter(|host| !is_entity(host))
                .filter(|host| parent.is_none_or(|parent| is_under(host, parent)))
                .map(|host| format!("*{host}"))
                .collect()
        };
        if hosts.contains(&"*") {
            out.push(hide_rule(selector, None, &kept_in(None)));
            continue;
        }
        for host in hosts {
            if !is_entity(host) && !exceptions.iter().any(|other| is_under(host, other)) {
                out.push(hide_rule(selector, Some(host), &kept_in(Some(host))));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::user_filters::parse;

    #[test]
    fn hiding_rules_become_webkit_rules_for_their_sites() {
        assert_eq!(
            hiding_rules(&parse("example.org,m.example.com##.promo\n##body\n")),
            vec![
                r#"{"action":{"selector":".promo","type":"css-display-none"},"trigger":{"resource-type":["document"],"url-filter":"^[^:]+://+([^:/]+\\.)?example\\.org[^a-zA-Z0-9_.%-]"}}"#,
                r#"{"action":{"selector":".promo","type":"css-display-none"},"trigger":{"resource-type":["document"],"url-filter":"^[^:]+://+([^:/]+\\.)?m\\.example\\.com[^a-zA-Z0-9_.%-]"}}"#,
                r#"{"action":{"selector":"body","type":"css-display-none"},"trigger":{"url-filter":".*"}}"#,
            ]
        );
    }

    #[test]
    fn hiding_exceptions_keep_their_sites_visible() {
        let hiding = hiding_rules(&parse(concat!(
            "##.a\nnews.example#@#.a\n",
            "example.com##.b\nshop.example.com#@#.b\n",
            "sub.example.net##.c\nexample.net#@#.c\n",
            "##.d\n#@#.d\n",
        )));
        assert_eq!(hiding.len(), 2);
        assert!(hiding[0].contains(r#""unless-domain":["*news.example"]"#));
        assert!(hiding[1].contains(r"example\\.com["));
        assert!(hiding[1].contains(r#""unless-domain":["*shop.example.com"]"#));
    }

    #[test]
    fn only_a_page_itself_turns_on_the_rules_for_its_site() {
        let hiding = hiding_rules(&parse(concat!(
            "example.com##.a\n",
            "example.com##.b\nshop.example.com#@#.b\n",
            "##.c\nnews.example#@#.c\n",
        )));
        assert_eq!(hiding.len(), 3);
        assert!(
            hiding
                .iter()
                .all(|rule| rule.contains(r#""resource-type":["document"]"#))
        );
    }

    #[test]
    fn hiding_rules_webkit_cant_run_are_left_out() {
        let hiding = hiding_rules(&parse(concat!(
            "example.com##div:has-text(Ad)\n",
            "example.*##.everywhere\n",
            "example.org#@#.only-in-another-list\n",
            "example.net##.fine\n",
        )));
        assert_eq!(hiding.len(), 1);
        assert!(hiding[0].contains(".fine"));
    }
}
