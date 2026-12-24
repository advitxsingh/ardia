use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Event {
    Started,
    ProgressFilled,
    Stop { still_loading: bool },
    Flush { still_loading: bool },
    Committed,
    Finished { still_loading: bool },
    NewerSent,
    Settled,
}

const STILL: Event = Event::Stop {
    still_loading: true,
};
const ENDED: Event = Event::Stop {
    still_loading: false,
};
const LEFTOVER: Event = Event::Finished {
    still_loading: true,
};
const FINISHED: Event = Event::Finished {
    still_loading: false,
};

#[derive(Debug, Default, PartialEq, Eq)]
struct Seen {
    dropped: bool,
    owes_stop: bool,
    shows_committed: bool,
}

fn seen(load: StoppedLoad) -> Seen {
    Seen {
        dropped: load.dropped(),
        owes_stop: load.owes_stop(),
        shows_committed: load.shows_committed(),
    }
}

fn expected(history: &[Event]) -> Seen {
    let Some(start) = history.iter().rposition(|event| *event == Event::Started) else {
        return Seen::default();
    };
    let mut parts = history[start + 1..]
        .split(|event| *event == Event::Committed)
        .enumerate()
        .peekable();
    let mut current = Seen::default();
    while let Some((commits, part)) = parts.next() {
        let committed = commits > 0;
        let lets_go = if committed {
            LEFTOVER
        } else {
            Event::ProgressFilled
        };
        let let_go = part
            .iter()
            .position(|event| *event == lets_go)
            .unwrap_or(part.len());
        let since_newer = |at: usize| {
            part[..at]
                .iter()
                .rposition(|event| *event == Event::NewerSent)
                .map_or(0, |newer| newer + 1)
        };
        let dropped_by = |at: usize| {
            (since_newer(at).max(let_go)..at)
                .any(|at| part[at] == STILL || (committed && at == let_go))
        };
        let over = part.iter().enumerate().any(|(at, event)| match *event {
            Event::Settled => true,
            ENDED => !dropped_by(at),
            FINISHED | Event::NewerSent => committed && at < let_go,
            _ => false,
        });
        let outlived_by_newer = part
            .iter()
            .rfind(|event| matches!(event, Event::NewerSent | Event::Stop { .. }))
            == Some(&Event::NewerSent);
        if over || (parts.peek().is_some() && outlived_by_newer) {
            return Seen::default();
        }
        let dropped = dropped_by(part.len());
        current = Seen {
            dropped,
            owes_stop: !committed
                && let_go < part.len()
                && !dropped
                && (since_newer(part.len())..let_go).any(|at| part[at] == STILL),
            shows_committed: dropped || (committed && let_go == part.len()),
        };
    }
    current
}

fn walk(load: StoppedLoad, history: &mut Vec<Event>, left: usize, walked: &mut usize) {
    *walked += 1;
    assert_eq!(seen(load), expected(history), "{history:?}");
    if left == 0 {
        return;
    }
    for event in [
        Event::Started,
        Event::ProgressFilled,
        STILL,
        ENDED,
        Event::Flush {
            still_loading: true,
        },
        Event::Flush {
            still_loading: false,
        },
        Event::Committed,
        LEFTOVER,
        FINISHED,
        Event::NewerSent,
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
            Event::Committed => {
                next.committed();
                event
            }
            LEFTOVER if load.dropped() => continue,
            Event::Finished { still_loading } => {
                next.finished(still_loading);
                event
            }
            Event::NewerSent => {
                assert_eq!(next.replaced(), load.shows_committed(), "{history:?}");
                assert_eq!(seen(next), Seen::default(), "{history:?}");
                event
            }
            Event::Settled => {
                assert_eq!(next.settled(), load.dropped(), "{history:?}");
                assert_eq!(next, StoppedLoad::default(), "{history:?}");
                event
            }
            Event::Flush { .. } if !load.owes_stop() => continue,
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
        walk(next, history, left - 1, walked);
        history.pop();
    }
}

#[test]
fn every_order_of_events_ends_only_a_load_webkit_let_go_of_without_saying_so() {
    let mut walked = 0;
    walk(StoppedLoad::default(), &mut Vec::new(), 7, &mut walked);
    assert!(walked > 1_000_000, "walked only {walked} histories");
}

#[test]
fn a_dropped_load_that_shows_again_after_a_refused_newer_one_is_dropped_again() {
    let mut load = StoppedLoad::default();
    load.started();
    load.progress_filled();
    load.stop_pressed();
    assert!(load.stop_sent(true));
    assert!(load.replaced());
    assert!(!load.dropped() && !load.owes_stop());
    load.stop_pressed();
    assert!(load.stop_sent(true));
    assert!(load.dropped());
}
