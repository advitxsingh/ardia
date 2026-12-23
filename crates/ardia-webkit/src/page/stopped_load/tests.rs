use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Event {
    Started,
    ProgressFilled,
    LostByWebKit,
    Reopened,
    Stop { still_loading: bool },
    Flush { still_loading: bool },
    Failed { still_loading: bool },
    Settled,
}

const STILL: Event = Event::Stop {
    still_loading: true,
};
const ENDED: Event = Event::Stop {
    still_loading: false,
};

fn expected(history: &[Event]) -> (bool, bool) {
    let Some(start) = history.iter().rposition(|event| *event == Event::Started) else {
        return (false, false);
    };
    let load = &history[start + 1..];
    let filled = load
        .iter()
        .position(|event| matches!(event, Event::ProgressFilled | Event::LostByWebKit))
        .unwrap_or(load.len());
    let lost = (filled..load.len()).find(|at| load[*at] == STILL);
    let over = load.iter().enumerate().any(|(at, event)| {
        *event == Event::Settled || (*event == ENDED && lost.is_none_or(|lost| at < lost))
    });
    let owes = filled < load.len() && lost.is_none() && load[..filled].contains(&STILL);
    (!over && lost.is_some(), !over && owes)
}

fn last(history: &[Event], wanted: Event) -> Option<usize> {
    history.iter().rposition(|event| *event == wanted)
}

fn waits_to_reopen(history: &[Event]) -> bool {
    last(history, Event::LostByWebKit).is_some_and(|lost| {
        [Event::Started, Event::Reopened]
            .iter()
            .all(|event| last(history, *event) < Some(lost))
    })
}

fn reopens(history: &[Event]) -> bool {
    let ended = [Event::Settled, STILL, ENDED];
    waits_to_reopen(history)
        && last(history, Event::Started)
            .is_some_and(|start| !history[start..].iter().any(|event| ended.contains(event)))
}

fn walk(load: StoppedLoad, history: &mut Vec<Event>, left: usize, seen: &mut usize) {
    *seen += 1;
    assert_eq!(
        (load.dropped(), load.owes_stop()),
        expected(history),
        "{history:?}"
    );
    if left == 0 {
        return;
    }
    for event in [
        Event::Started,
        Event::ProgressFilled,
        Event::LostByWebKit,
        STILL,
        ENDED,
        Event::Flush {
            still_loading: true,
        },
        Event::Flush {
            still_loading: false,
        },
        Event::Failed {
            still_loading: true,
        },
        Event::Failed {
            still_loading: false,
        },
        Event::Settled,
    ] {
        let mut next = load;
        let recorded = match event {
            Event::Started => {
                next.started();
                event
            }
            Event::ProgressFilled => {
                assert_eq!(next.progress_filled(), next.owes_stop(), "{history:?}");
                event
            }
            Event::LostByWebKit => {
                next.lost_by_webkit();
                event
            }
            Event::Settled => {
                assert_eq!(next.settled(), load.dropped(), "{history:?}");
                assert_eq!(next, StoppedLoad::default(), "{history:?}");
                event
            }
            Event::Failed { still_loading } => {
                next.failed(still_loading);
                if load.dropped() || (still_loading && waits_to_reopen(history)) {
                    assert_eq!(next, load, "{history:?}");
                    continue;
                }
                assert_eq!(next, StoppedLoad::default(), "{history:?}");
                Event::Settled
            }
            Event::Reopened => continue,
            Event::Flush { .. } if !load.owes_stop() => {
                let reopened = next.take_lost();
                assert_eq!(reopened, reopens(history), "{history:?}");
                if !reopened {
                    continue;
                }
                assert!(!next.take_lost(), "{history:?}");
                Event::Reopened
            }
            Event::Stop { still_loading } | Event::Flush { still_loading } => {
                if still_loading && load.dropped() {
                    continue;
                }
                next.stop_pressed();
                let newly = next.stop_sent(still_loading);
                assert_eq!(newly, next.dropped() && !load.dropped(), "{history:?}");
                assert!(!next.owes_stop(), "{history:?}");
                Event::Stop { still_loading }
            }
        };
        history.push(recorded);
        walk(next, history, left - 1, seen);
        history.pop();
    }
}

#[test]
fn every_order_of_events_ends_or_reopens_only_a_load_webkit_let_go_and_never_loads_after_stop() {
    let mut seen = 0;
    walk(StoppedLoad::default(), &mut Vec::new(), 7, &mut seen);
    assert!(seen > 50_000, "walked only {seen} histories");
}

#[test]
fn only_a_history_step_back_at_its_own_address_after_a_redirect_is_lost() {
    let (item, other) = ("https://a.test/item", "https://b.test/");
    let asked = |url: &str, history, repeatable| Asked {
        url: url.to_owned(),
        history,
        repeatable,
    };
    for (history, target, repeatable, lost) in [
        (true, other, true, true),
        (true, other, false, true),
        (false, other, true, false),
        (true, item, true, false),
    ] {
        let mut step = HistoryStep::default();
        step.asked(asked(item, history, true));
        step.started();
        assert!(!step.returned_to(item));
        step.asked(asked(target, history, repeatable));
        assert!(!step.returned_to(other));
        assert_eq!(step.returned_to(item), lost);
        let redirect = step.take_redirect();
        assert_eq!(redirect.as_deref(), repeatable.then_some(target));
        assert!(!step.returned_to(item));
    }
}
