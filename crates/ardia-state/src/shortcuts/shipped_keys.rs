use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;

use super::*;

const NEEDS_A_YES: &str = "a key changes: this needs the owner's own yes, name the message";
const PLATFORMS: [(&str, Platform); 3] = [
    ("mac", Platform::Mac),
    ("windows", Platform::Windows),
    ("linux", Platform::Linux),
];

type Keys = BTreeMap<String, BTreeMap<String, String>>;
type TextFieldKeys = BTreeMap<String, BTreeSet<String>>;

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Shipped {
    keys: Keys,
    text_fields_first: TextFieldKeys,
    allowed: Allowed,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Allowed {
    keys: Vec<KeyChange>,
    text_fields_first: Vec<TextFieldChange>,
    results: Vec<ResultChange>,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct KeyChange {
    os: String,
    key: String,
    was: Option<String>,
    now: Option<String>,
    owner_said: String,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TextFieldChange {
    os: String,
    keys: BTreeSet<String>,
    owner_said: String,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ResultChange {
    os: String,
    key: String,
    command: String,
    now: String,
    owner_said: String,
}

fn shipped() -> Shipped {
    serde_json::from_str(include_str!("shipped_keys.json")).expect("shipped_keys.json reads")
}

fn default_keys() -> Keys {
    let profiles: Vec<ProfileId> = (1..=PROFILE_SHORTCUTS)
        .map(|n| ProfileId::new(format!("profile-{n}")))
        .collect();
    let keys_on = |platform| {
        let mut keys: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for source in default_sources(platform, &profiles) {
            for key in source.keys {
                let commands = keys.entry(key.format(platform)).or_default();
                if !commands.contains(&source.id) {
                    commands.push(source.id.clone());
                }
            }
        }
        let joined = |(key, commands): (String, Vec<String>)| (key, commands.join(", "));
        keys.into_iter().map(joined).collect()
    };
    PLATFORMS
        .map(|(os, platform)| (os.to_owned(), keys_on(platform)))
        .into()
}

fn text_field_keys() -> TextFieldKeys {
    let typed_on = |platform| {
        let mut typed = BTreeSet::new();
        for bits in 0..32_u8 {
            let modifiers = Modifiers {
                control: bits & 1 != 0,
                option: bits & 2 != 0,
                shift: bits & 4 != 0,
                command: bits & 8 != 0,
                function: bits & 16 != 0,
            };
            for key in [
                Key::Char('l'),
                Key::Char('2'),
                Key::Space,
                Key::Enter,
                Key::Tab,
                Key::Backspace,
                Key::Left,
                Key::Function(5),
            ] {
                let shortcut = Shortcut::new(key, modifiers);
                if shortcut.text_field_takes_first(platform) {
                    typed.insert(shortcut.format(platform));
                }
            }
        }
        typed
    };
    PLATFORMS
        .map(|(os, platform)| (os.to_owned(), typed_on(platform)))
        .into()
}

fn problems(shipped: &Shipped, keys: &Keys, text_fields: &TextFieldKeys) -> Vec<String> {
    let mut expected = shipped.clone();
    let mut found = Vec::new();
    let mut said = |what: String, owner_said: &str| {
        if owner_said.trim().is_empty() {
            found.push(format!("{what}: {NEEDS_A_YES}"));
        }
    };
    for change in &shipped.allowed.keys {
        said(format!("{} {}", change.os, change.key), &change.owner_said);
        let keys = expected.keys.entry(change.os.clone()).or_default();
        let was = match change.now.clone() {
            Some(now) => keys.insert(change.key.clone(), now),
            None => keys.remove(&change.key),
        };
        assert_eq!(was, change.was, "{} {}", change.os, change.key);
    }
    for change in &shipped.allowed.text_fields_first {
        said(format!("{} text fields", change.os), &change.owner_said);
        let typed = expected.text_fields_first.entry(change.os.clone());
        typed.or_default().extend(change.keys.clone());
    }
    for change in &shipped.allowed.results {
        said(format!("{} {}", change.os, change.key), &change.owner_said);
        assert_eq!(
            shipped.keys[&change.os].get(&change.key),
            Some(&change.command)
        );
        assert!(!change.now.is_empty(), "{} {}", change.os, change.key);
    }
    for (os, _) in PLATFORMS {
        let (was, now) = (&expected.keys[os], &keys[os]);
        let changed: BTreeSet<&String> = was.keys().chain(now.keys()).collect();
        for key in changed {
            let (was, now) = (was.get(key), now.get(key));
            if was != now {
                let ran = |command: Option<&String>| command.map_or("nothing", |c| c).to_owned();
                let (was, now) = (ran(was), ran(now));
                found.push(format!("{os} {key} ran {was}, now {now}: {NEEDS_A_YES}"));
            }
        }
        for key in expected.text_fields_first[os].symmetric_difference(&text_fields[os]) {
            found.push(format!(
                "{os} {key} in a text field, typed or shortcut: {NEEDS_A_YES}"
            ));
        }
    }
    found
}

#[test]
fn no_default_key_changes_without_the_owners_yes() {
    let found = problems(&shipped(), &default_keys(), &text_field_keys());
    assert!(found.is_empty(), "\n{}\n", found.join("\n"));
}

#[test]
fn every_kind_of_key_change_is_refused() {
    let mut list = shipped();
    let (keys, typed) = (default_keys(), text_field_keys());
    assert_eq!(problems(&list, &keys, &typed), Vec::<String>::new());
    let refused = |list: &Shipped, change: &dyn Fn(&mut Keys, &mut TextFieldKeys)| {
        let (mut keys, mut typed) = (keys.clone(), typed.clone());
        change(&mut keys, &mut typed);
        let found = problems(list, &keys, &typed);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].ends_with(NEEDS_A_YES), "{found:?}");
    };
    for (os, _) in PLATFORMS {
        refused(&list, &|keys, _| {
            keys.get_mut(os)
                .unwrap()
                .insert("F13".into(), "stop".into());
        });
        refused(&list, &|keys, _| {
            keys.get_mut(os).unwrap().pop_first();
        });
        refused(&list, &|keys, _| {
            *keys.get_mut(os).unwrap().values_mut().next().unwrap() = "other".into();
        });
        refused(&list, &|_, typed| {
            typed.get_mut(os).unwrap().insert("F13".into());
        });
    }
    refused(&list, &|_, typed| {
        typed.get_mut("mac").unwrap().pop_first();
    });
    list.allowed.text_fields_first[0].owner_said.clear();
    refused(&list, &|_, _| {});
}
