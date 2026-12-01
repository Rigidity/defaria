use super::*;
use crate::content::fixture;

fn quest(id: &str) -> &'static Quest {
    fixture().quest(id).unwrap()
}

/// Only the quests with nothing before them are open at first; each
/// opens as all it follows are done.
#[test]
fn quests_open_once_what_they_follow_is_done() {
    let content = fixture();
    let mut log = QuestLog::default();
    let open = |log: &QuestLog| -> Vec<&str> {
        log.open(content)
            .map(|i| content.quests[i].id.as_str())
            .collect()
    };
    assert_eq!(open(&log), ["fixture:waystone"]);
    log.done.insert("fixture:waystone".into());
    assert_eq!(open(&log), ["fixture:descend", "fixture:gather"]);
    log.done.insert("fixture:gather".into());
    assert_eq!(open(&log), ["fixture:descend"]);
    log.done.insert("fixture:descend".into());
    assert_eq!(open(&log), ["fixture:tools"]);
}

/// Counts go up to the goal's and no further; a met goal stays met,
/// even when set lower.
#[test]
fn goals_count_up_and_stay_met() {
    let gather = quest("fixture:gather");
    let mut log = QuestLog::default();
    assert_eq!(log.progress(gather, 1), 0);
    assert!(log.add(gather, 1, 3));
    assert_eq!(log.progress(gather, 1), 3);
    assert_eq!(log.progress.get("fixture:gather").unwrap(), &[0, 3]);
    assert!(!log.is_met(gather, 1));
    assert!(log.set(gather, 1, 2), "unmet goals go down too");
    assert!(log.add(gather, 1, 10));
    assert_eq!(log.progress(gather, 1), 4);
    assert!(log.is_met(gather, 1));
    assert!(!log.set(gather, 1, 0), "a met goal stays met");
    assert!(!log.add(gather, 1, 1));
    assert!(!log.set(gather, 1, 4));
    assert!(!log.set(gather, 7, 1), "there's no goal 7");
}

/// A quest whose goals are all met is done, its progress gone, and
/// those that follow open.
#[test]
fn finish_marks_done_the_quests_whose_goals_are_met() {
    let content = fixture();
    let mut log = QuestLog::default();
    let waystone = quest("fixture:waystone");
    assert!(log.finish(content).is_empty());
    log.set(waystone, 0, 1);
    assert_eq!(
        log.finish(content),
        [content.quest_index("fixture:waystone").unwrap()]
    );
    assert!(log.is_done(waystone));
    assert!(log.progress.is_empty());
    assert_eq!(log.progress(waystone, 0), 1, "a done quest's goals are met");
    assert!(log.finish(content).is_empty(), "once");
    let gather = quest("fixture:gather");
    log.set(gather, 0, 2);
    assert!(log.finish(content).is_empty(), "one goal of two");
    log.set(gather, 1, 4);
    assert_eq!(
        log.finish(content),
        [content.quest_index("fixture:gather").unwrap()]
    );
}

/// A log round-trips through its saved form, and a quest no mod has
/// any more is kept.
#[test]
fn a_log_saves_and_loads() {
    let mut log = QuestLog::default();
    log.done.insert("fixture:waystone".into());
    log.done.insert("gone:quest".into());
    log.progress.insert("fixture:gather".into(), vec![1, 3]);
    let text = json5::to_string(&log).unwrap();
    assert_eq!(json5::from_str::<QuestLog>(&text).unwrap(), log);
    assert_eq!(
        json5::from_str::<QuestLog>("{}").unwrap(),
        QuestLog::default()
    );
}
