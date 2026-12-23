use std::collections::HashSet;

use serde_json::value::RawValue;
use sha2::{Digest, Sha256};

use crate::packer::NetworkRule;
use crate::user_filters::Bisect;

pub fn split(list: &str) -> Vec<&str> {
    serde_json::from_str::<Vec<&RawValue>>(list)
        .map(|rules| rules.into_iter().map(RawValue::get).collect())
        .unwrap_or_default()
}

pub fn digest(rule: &str) -> String {
    let hash = Sha256::digest(rule.as_bytes());
    hash.iter().take(16).map(|b| format!("{b:02x}")).collect()
}

impl Bisect {
    pub fn patient(count: usize) -> Self {
        let mut search = Self::new(count);
        search.limit *= 4;
        search
    }

    pub fn refused(&self) -> &[usize] {
        &self.bad
    }

    pub fn untested(&self) -> Vec<usize> {
        self.pending.iter().flat_map(Clone::clone).collect()
    }
}

pub(crate) fn drop_rules(rules: &mut Vec<NetworkRule>, refused: &HashSet<String>) -> usize {
    let before = rules.len();
    rules.retain(|rule| !refused.contains(&digest(&rule.json)));
    before - rules.len()
}

pub(crate) fn drop_lines(lines: &mut String, refused: &HashSet<String>) -> usize {
    let mut dropped = 0;
    let mut kept = String::with_capacity(lines.len());
    for (header, group) in lines.lines().filter_map(|line| line.split_once('\t')) {
        let list = format!("[{group}]");
        let mut rules = split(&list);
        let before = rules.len();
        rules.retain(|rule| !refused.contains(&digest(rule)));
        dropped += before - rules.len();
        if !rules.is_empty() {
            kept.extend([header, "\t", &rules.join(","), "\n"]);
        }
    }
    *lines = kept;
    dropped
}

#[cfg(test)]
mod tests {
    use std::io::Write as _;
    use std::path::Path;

    use super::*;
    use crate::phone::{Built, ListText, PhoneList, build, build_without};

    const BAD: &str = r#"{"action":{"type":"block"},"trigger":{"url-filter":"("}}"#;
    const BAD_ALLOW: &str =
        r#"{"action":{"type":"ignore-previous-rules"},"trigger":{"url-filter":"("}}"#;

    fn good(n: usize) -> String {
        format!(r#"{{"action":{{"type":"block"}},"trigger":{{"url-filter":"r{n}[,\"]"}}}}"#)
    }

    fn write_rules(dir: &Path, id: &str, text: &str) {
        let mut encoder =
            flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::fast());
        encoder.write_all(text.as_bytes()).unwrap();
        std::fs::write(dir.join(format!("{id}.rules")), encoder.finish().unwrap()).unwrap();
    }

    fn bundled(id: &str) -> PhoneList {
        PhoneList {
            id: id.to_owned(),
            text: ListText::Bundled,
        }
    }

    fn compiles(list: &str) -> bool {
        !list.contains(r#""url-filter":"(""#)
    }

    fn found(list: &str) -> (Vec<String>, Vec<String>) {
        let rules = split(list);
        let mut bisect = Bisect::patient(rules.len());
        while let Some(range) = bisect.next() {
            let compiled = compiles(&rules[range.clone()].join(","));
            bisect.record(range, compiled);
        }
        let digests = |places: &[usize]| places.iter().map(|at| digest(rules[*at])).collect();
        (digests(bisect.refused()), digests(&bisect.untested()))
    }

    fn left_out(built: &Built, id: &str) -> u64 {
        built.left_out.get(id).copied().unwrap_or_default()
    }

    #[test]
    fn a_search_names_exactly_the_refused_rules_for_every_mix() {
        for count in 1..=7usize {
            for failing in 0u32..1 << count {
                let rules: Vec<String> = (0..count)
                    .map(|n| match failing & 1 << n {
                        0 => good(n),
                        _ => BAD.replace("block", &format!("block{n}")),
                    })
                    .collect();
                let (mut refused, untested) = found(&format!("[{}]", rules.join(",")));
                let expected: Vec<String> = rules
                    .iter()
                    .filter(|rule| !compiles(rule))
                    .map(|rule| digest(rule))
                    .collect();
                refused.sort_by_key(|item| expected.iter().position(|other| other == item));
                assert_eq!(refused, expected, "{count} {failing:b}");
                assert!(untested.is_empty(), "{count} {failing:b}");
            }
        }
        assert!(split("not json").is_empty());
    }

    #[test]
    fn a_search_that_runs_out_of_checks_keeps_untested_rules_apart_from_refused_ones() {
        let rules: Vec<String> = (0..4000)
            .map(|n| match n % 2 {
                0 => good(n),
                _ => BAD.replace("block", &format!("block{n}")),
            })
            .collect();
        let (refused, untested) = found(&format!("[{}]", rules.join(",")));
        let bad: HashSet<String> = rules
            .iter()
            .filter(|rule| !compiles(rule))
            .map(|rule| digest(rule))
            .collect();
        assert!(!refused.is_empty() && !untested.is_empty());
        assert!(refused.iter().all(|rule| bad.contains(rule)));
        let out: HashSet<String> = refused.into_iter().chain(untested).collect();
        assert!(bad.is_subset(&out));
    }

    #[test]
    fn a_refused_exception_leaves_every_lists_blocks_in_place_and_counts_for_its_own_list() {
        let dir = tempfile::tempdir().unwrap();
        write_rules(
            dir.path(),
            "ads",
            &format!(
                "b1\t{}\nb1\t{BAD}\np1.2.5\t{},{BAD},{}\n",
                good(1),
                good(2),
                good(3)
            ),
        );
        write_rules(
            dir.path(),
            "unbreak",
            &format!("a1\t{BAD_ALLOW}\nb1\t{}\n", good(4)),
        );
        let lists = [bundled("ads"), bundled("unbreak")];
        let first = build(Some(dir.path()), &lists);
        assert!(first.left_out.is_empty());
        assert!(first.chunks.iter().all(|chunk| !compiles(&chunk.json)));

        let refused: HashSet<String> = first
            .chunks
            .iter()
            .flat_map(|chunk| found(&chunk.json).0)
            .collect();
        assert_eq!(refused, HashSet::from([digest(BAD), digest(BAD_ALLOW)]));

        let clean = build_without(Some(dir.path()), &lists, &refused);
        assert!(clean.chunks.iter().all(|chunk| compiles(&chunk.json)));
        assert_eq!(clean.chunks.len(), first.chunks.len());
        let all: String = clean.chunks.iter().map(|c| c.json.as_str()).collect();
        assert!((1..=4).all(|n| all.contains(&good(n))));
        assert!(all.contains(&format!("{},{}", good(2), good(3))));
        assert_eq!(left_out(&clean, "ads"), 2);
        assert_eq!(left_out(&clean, "unbreak"), 1);
        assert_eq!(
            clean,
            build_without(Some(dir.path()), &lists, &refused),
            "the same refused rules give the same chunk versions"
        );
    }

    #[test]
    fn a_refused_filter_line_is_counted_and_the_rest_of_the_list_stays() {
        let mine = [PhoneList {
            id: "mine".to_owned(),
            text: ListText::Filters("||ads.example^\n||tracker.example^\n".to_owned()),
        }];
        let first = build(None, &mine);
        let rule = split(&first.chunks[0].json)[0].to_owned();
        let clean = build_without(None, &mine, &HashSet::from([digest(&rule)]));
        assert_eq!(left_out(&clean, "mine"), 1);
        assert_eq!(clean.chunks[0].rule_count + 1, first.chunks[0].rule_count);
        assert!(clean.chunks[0].json.contains("tracker"));
        assert_ne!(clean.chunks[0].version, first.chunks[0].version);
    }
}
