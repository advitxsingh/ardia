use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Event {
    Started,
    ProgressFilled,
    Returned,
    Asked,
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

fn reopens(history: &[Event]) -> bool {
    let ended = [Event::Settled, STILL, ENDED];
    let lost = last(history, Event::LostByWebKit);
    last(history, Event::Started).is_some_and(|start| {
        lost > Some(start)
            && lost > last(history, Event::Reopened)
            && !history[start..].iter().any(|event| ended.contains(event))
    })
}

fn still_returned(history: &[Event], at: usize) -> bool {
    !history[at + 1..].iter().any(|event| {
        let over = [
            Event::Started,
            Event::Returned,
            Event::Asked,
            Event::Reopened,
        ];
        over.contains(event) || *event == Event::Settled
    })
}

const ITEM: &str = "https://a.test/item";

fn asked(url: &str) -> Asked {
    Asked {
        url: url.to_owned(),
        history: true,
        repeatable: true,
        in_new_process: false,
    }
}

fn walk(
    load: StoppedLoad,
    step: &HistoryStep,
    history: &mut Vec<Event>,
    left: usize,
    seen: &mut usize,
) {
    *seen += 1;
    assert_eq!(
        (load.dropped(), load.owes_stop()),
        expected(history),
        "{history:?}"
    );
    for at in (0..history.len()).filter(|at| history[*at] == Event::Returned) {
        let returned = step.still_returned(at as u64);
        assert_eq!(returned, still_returned(history, at), "{at} {history:?}");
    }
    if left == 0 {
        return;
    }
    for event in [
        Event::Started,
        Event::ProgressFilled,
        Event::Returned,
        Event::Asked,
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
        let mut step = step.clone();
        let recorded = match event {
            Event::Started => {
                step.page_asked();
                step.allowed(asked(ITEM));
                step.started();
                next.started();
                event
            }
            Event::ProgressFilled => {
                assert_eq!(next.progress_filled(), next.owes_stop(), "{history:?}");
                event
            }
            Event::Returned => {
                step.page_asked();
                step.allowed(asked("https://b.test/"));
                let returned = step.returned_to(ITEM, history.len() as u64);
                let runs = last(history, Event::Started) > last(history, Event::Settled);
                assert_eq!(returned, runs, "{history:?}");
                if !returned {
                    continue;
                }
                event
            }
            Event::Asked => {
                step.page_asked();
                step.allowed(asked(ITEM));
                event
            }
            Event::LostByWebKit => {
                let returned = last(history, Event::Returned);
                if !returned.is_some_and(|at| step.still_returned(at as u64)) {
                    continue;
                }
                next.lost_by_webkit();
                event
            }
            Event::Settled => {
                step.settled();
                assert_eq!(next.settled(), load.dropped(), "{history:?}");
                assert_eq!(next, StoppedLoad::default(), "{history:?}");
                event
            }
            Event::Failed { still_loading } => {
                next.failed(still_loading);
                if load.dropped() || still_loading {
                    assert_eq!(next, load, "{history:?}");
                    continue;
                }
                step.settled();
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
                let kept =
                    last(history, Event::Returned).is_some_and(|at| still_returned(history, at));
                let redirect = step.take_redirect().map(|asked| asked.url);
                assert_eq!(redirect.as_deref(), kept.then_some("https://b.test/"));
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
        walk(next, &step, history, left - 1, seen);
        history.pop();
    }
}

#[test]
fn every_order_of_events_ends_or_reopens_only_a_load_webkit_let_go_and_never_loads_after_stop() {
    let mut seen = 0;
    let (load, step) = (StoppedLoad::default(), HistoryStep::default());
    walk(load, &step, &mut Vec::new(), 7, &mut seen);
    assert!(seen > 50_000, "walked only {seen} histories");
}

#[test]
fn only_a_history_step_back_at_its_own_address_after_a_redirect_asks_the_page() {
    let other = "https://b.test/";
    for (history, target, repeatable, in_new_process, asks) in [
        (true, other, true, false, true),
        (true, other, false, false, true),
        (true, other, true, true, false),
        (false, other, true, false, false),
        (true, ITEM, true, false, false),
    ] {
        let mut step = HistoryStep::default();
        step.allowed(Asked {
            history,
            ..asked(ITEM)
        });
        step.started();
        assert!(!step.returned_to(ITEM, 1));
        step.allowed(Asked {
            repeatable,
            in_new_process,
            ..asked(target)
        });
        assert!(!step.returned_to(other, 2));
        assert_eq!(step.returned_to(ITEM, 3), asks);
        assert!(!step.returned_to(ITEM, 4));
        assert_eq!(step.still_returned(3), asks);
        let redirect = step.take_redirect().map(|asked| asked.repeatable);
        assert_eq!(redirect, asks.then_some(repeatable));
    }
}
