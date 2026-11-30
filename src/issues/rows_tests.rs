use super::*;
use crate::issues::release::Kind;
use crate::workflow::{StateId, default_workflow};

fn st(id: &str) -> StateId {
    StateId::parse(id).unwrap()
}
fn v(text: &str) -> Version {
    Version::parse(text).unwrap()
}

fn issue(number: u32, state: &str) -> Issue {
    Issue {
        number,
        title: format!("Issue {number}"),
        criteria: vec!["It works".into()],
        state: st(state),
        assigned: None,
        assignment_history: Vec::new(),
        authorship: Vec::new(),
        owner: None,
        reviewer: None,
        qa_owner: None,
        next_step: String::new(),
        blocker: String::new(),
        waits_for: None,
        requirements: Vec::new(),
        priority: 0,
        created_at: 100,
        updated_at: 100 + u64::from(number),
        history: Vec::new(),
        kind: Kind::Issue,
        version: None,
        release: None,
    }
}
fn in_release(number: u32, state: &str, version: &str) -> Issue {
    let mut issue = issue(number, state);
    issue.release = Some(v(version));
    issue
}
fn release_card(number: u32, version: &str) -> Issue {
    let mut card = issue(number, "planning");
    card.kind = Kind::Release;
    card.version = Some(v(version));
    card
}

fn numbers(page: &RowsPage) -> Vec<u32> {
    page.rows.iter().map(|r| r.number).collect()
}

fn run(
    issues: &[Issue],
    ranked: Option<&[(u32, String)]>,
    filter: &RowFilter,
    sort: Option<Sort>,
    page: usize,
) -> RowsPage {
    select(
        &default_workflow(),
        issues,
        ranked,
        filter,
        sort,
        page,
        &|_| false,
    )
}

fn sort(col: Column, dir: Direction) -> Option<Sort> {
    Some(Sort { col, dir })
}

/* REQ-043: A-1 AC-34, AC-37: every issue is a row, closed and released
included, newest first without a search (created, descending, then the
higher number), with the columns the List shows. */
#[test]
fn lists_every_issue_newest_first_with_its_columns() {
    let mut a = issue(1, "closed");
    a.created_at = 300;
    let mut b = issue(2, "released");
    b.created_at = 200;
    b.assigned = Some("shop-developer-1".into());
    b.reviewer = Some("shop-reviewer-1".into());
    b.qa_owner = Some("shop-qa-1".into());
    b.requirements = vec!["REQ-043".into()];
    let mut c = issue(3, "defined");
    c.created_at = 200;
    let page = run(&[a, b, c], None, &RowFilter::default(), None, 0);
    assert_eq!(numbers(&page), [1, 3, 2]);
    assert_eq!((page.total, page.page, page.pages), (3, 0, 1));
    let row = &page.rows[2];
    assert_eq!(row.assigned.as_deref(), Some("shop-developer-1"));
    let wire = serde_json::to_value(row).unwrap();
    for legacy in ["owner", "reviewer", "qa_owner"] {
        assert!(
            wire.get(legacy).is_none(),
            "{legacy} is historical, not a current row column"
        );
    }
    assert_eq!(row.requirements, ["REQ-043"]);
    assert_eq!(row.requirement_labels, ["REQ-043"]);
    assert_eq!(
        (row.release.clone(), row.updated, row.snippet.clone()),
        (None, 102, None)
    );
}

/* REQ-043: A-1 AC-35: with a search, only the matches, in rank order, each
with its snippet. */
#[test]
fn a_search_keeps_only_the_matches_in_rank_order() {
    let issues = [issue(1, "defined"), issue(2, "defined"), issue(3, "qa")];
    let ranked = [
        (3, "the [cart]".to_owned()),
        (1, "a [cart] total".to_owned()),
    ];
    let page = run(&issues, Some(&ranked), &RowFilter::default(), None, 0);
    assert_eq!(numbers(&page), [3, 1]);
    assert_eq!(page.rows[0].snippet.as_deref(), Some("the [cart]"));
    // A match the issues no longer hold is skipped.
    let gone = [(9, "x".to_owned())];
    assert_eq!(
        run(&issues, Some(&gone), &RowFilter::default(), None, 0).total,
        0
    );
}

/* REQ-043: A-1 AC-36: state (any of), assigned (a name, or none), requirement
and release narrow the rows and combine with each other and the search. */
#[test]
fn filters_narrow_and_combine() {
    let mut a = issue(1, "defined");
    a.assigned = Some("dev".into());
    a.requirements = vec!["REQ-001".into()];
    let mut b = issue(2, "qa");
    b.assigned = Some("dev".into());
    let c = issue(3, "qa");
    let issues = [a, b, c];
    let states = RowFilter {
        states: vec![st("qa"), st("closed")],
        ..RowFilter::default()
    };
    assert_eq!(numbers(&run(&issues, None, &states, None, 0)), [3, 2]);
    let nobody = RowFilter {
        assigned: Some(AssignedFilter::parse("-")),
        ..states.clone()
    };
    assert_eq!(numbers(&run(&issues, None, &nobody, None, 0)), [3]);
    let dev = RowFilter {
        assigned: Some(AssignedFilter::parse("dev")),
        ..RowFilter::default()
    };
    assert_eq!(numbers(&run(&issues, None, &dev, None, 0)), [2, 1]);
    let req = RowFilter {
        requirement: Some("REQ-001".into()),
        ..dev.clone()
    };
    assert_eq!(numbers(&run(&issues, None, &req, None, 0)), [1]);
    // With a search: the filters apply to the matches.
    let ranked = [(3, String::new()), (2, String::new()), (1, String::new())];
    assert_eq!(numbers(&run(&issues, Some(&ranked), &dev, None, 0)), [2, 1]);
}

/* REQ-043: A-1 AC-34, AC-40: a row shows the version of the release its
issue is linked to (REQ-052), and none for an issue in no release. */
#[test]
fn a_row_shows_its_release_version() {
    let issues = [in_release(1, "qa", "0.7.0"), issue(2, "defined")];
    let page = run(&issues, None, &RowFilter::default(), None, 0);
    let release = |n: u32| {
        page.rows
            .iter()
            .find(|r| r.number == n)
            .and_then(|r| r.release.as_ref().map(Version::as_str))
    };
    assert_eq!(release(1), Some("0.7.0"));
    assert_eq!(release(2), None);
    // On the wire the version is the plain text the page shows.
    let wire = serde_json::to_value(&page.rows[1]).unwrap();
    assert_eq!(wire["number"], 1);
    assert_eq!(wire["release"], "0.7.0");
    assert!(serde_json::to_value(&page.rows[0]).unwrap()["release"].is_null());
}

/* REQ-043: A-1 AC-34: release cards are not rows, with or without a
search; the issues they link stay. */
#[test]
fn release_cards_are_not_rows() {
    let issues = [
        release_card(1, "0.7.0"),
        in_release(2, "qa", "0.7.0"),
        issue(3, "defined"),
    ];
    let all = RowFilter::default();
    let page = run(&issues, None, &all, None, 0);
    assert_eq!((numbers(&page), page.total), (vec![3, 2], 2));
    let ranked = [(1, String::new()), (2, String::new())];
    assert_eq!(numbers(&run(&issues, Some(&ranked), &all, None, 0)), [2]);
}

/* REQ-043: A-1 AC-36: the release filter keeps the issues linked to that
version, or with "-" the issues in no release, and combines with the others
and the search. */
#[test]
fn the_release_filter_keeps_that_release() {
    let mut a = in_release(1, "qa", "0.7.0");
    a.assigned = Some("dev".into());
    let b = in_release(2, "defined", "0.8.0");
    let mut c = issue(3, "qa");
    c.assigned = Some("dev".into());
    let issues = [a, b, c, release_card(4, "0.7.0")];
    let release = |text: Option<&str>| RowFilter {
        release: Some(text.map(str::to_owned)),
        ..RowFilter::default()
    };
    assert_eq!(
        numbers(&run(&issues, None, &release(Some("0.7.0")), None, 0)),
        [1]
    );
    assert_eq!(
        numbers(&run(&issues, None, &release(Some("0.8.0")), None, 0)),
        [2]
    );
    assert_eq!(run(&issues, None, &release(Some("9.9")), None, 0).total, 0);
    assert_eq!(numbers(&run(&issues, None, &release(None), None, 0)), [3]);
    let dev_in_none = RowFilter {
        assigned: Some(AssignedFilter::parse("dev")),
        ..release(None)
    };
    assert_eq!(numbers(&run(&issues, None, &dev_in_none, None, 0)), [3]);
    let ranked = [(2, String::new()), (1, String::new())];
    assert_eq!(
        numbers(&run(
            &issues,
            Some(&ranked),
            &release(Some("0.7.0")),
            None,
            0
        )),
        [1]
    );
}

/* REQ-043: A-1 AC-36: a requirement filter takes an id, never a label. */
#[test]
fn a_requirement_filter_takes_an_id_only() {
    for bad in ["REQ-1", "req-001", "cart", "REQ-001 OR 1"] {
        let filter = RowFilter {
            requirement: Some(bad.into()),
            ..RowFilter::default()
        };
        assert!(filter.check().is_err(), "{bad}");
    }
    let good = RowFilter {
        requirement: Some("REQ-043".into()),
        ..RowFilter::default()
    };
    assert_eq!(good.check(), Ok(()));
}

/* REQ-043: A-1 AC-37: each column sorts both ways; state in workflow order;
empty values last both ways; ties keep the order before the sort. */
#[test]
fn columns_sort_both_ways_with_empty_last() {
    let mut a = issue(1, "qa");
    a.assigned = Some("bob".into());
    a.title = "beta".into();
    let mut b = issue(2, "defined");
    b.assigned = Some("Alice".into());
    b.title = "Alpha".into();
    let c = issue(3, "review");
    let issues = [a, b, c];
    let all = RowFilter::default();
    let by = |col, dir| numbers(&run(&issues, None, &all, sort(col, dir), 0));
    assert_eq!(by(Column::Number, Direction::Desc), [3, 2, 1]);
    assert_eq!(by(Column::Title, Direction::Asc), [2, 1, 3]);
    assert_eq!(by(Column::State, Direction::Asc), [2, 3, 1]);
    assert_eq!(by(Column::State, Direction::Desc), [1, 3, 2]);
    assert_eq!(by(Column::Assigned, Direction::Asc), [2, 1, 3]);
    assert_eq!(by(Column::Assigned, Direction::Desc), [1, 2, 3]);
    // All empty: the default order (newest first) is kept.
    let unassigned = [issue(1, "qa"), issue(2, "defined"), issue(3, "review")];
    assert_eq!(
        numbers(&run(
            &unassigned,
            None,
            &all,
            sort(Column::Assigned, Direction::Desc),
            0
        )),
        [3, 2, 1]
    );
    assert_eq!(by(Column::Release, Direction::Asc), [3, 2, 1]);
    assert_eq!(by(Column::Updated, Direction::Desc), [3, 2, 1]);
    // A sort of a ranked list keeps only the matches.
    let ranked = [(3, String::new()), (1, String::new())];
    assert_eq!(
        numbers(&run(
            &issues,
            Some(&ranked),
            &all,
            sort(Column::Number, Direction::Asc),
            0
        )),
        [1, 3]
    );
}

/* REQ-043: A-1 AC-37: the release column sorts by version both ways, issues
in no release last. */
#[test]
fn the_release_column_sorts_with_no_release_last() {
    let issues = [
        in_release(1, "qa", "0.8.0"),
        issue(2, "defined"),
        in_release(3, "qa", "0.7.0"),
    ];
    let all = RowFilter::default();
    let by = |dir| numbers(&run(&issues, None, &all, sort(Column::Release, dir), 0));
    assert_eq!(by(Direction::Asc), [3, 1, 2]);
    assert_eq!(by(Direction::Desc), [1, 3, 2]);
}

/* REQ-043: A-1 AC-37: release versions sort in semver order, numbers as
numbers (0.7.0 before 0.10.0), a pre-release before its release, build
metadata ignored; issues in no release stay last both ways. */
#[test]
fn the_release_column_sorts_versions_in_semver_order() {
    let order = [
        "0.9",
        "0.10.0-rc.1",
        "0.10.0",
        "0.10.1",
        "1.0.0-alpha",
        "1.0.0-alpha.1",
        "1.0.0-beta",
        "1.0.0",
    ];
    // Created in no particular order, so newest first is no version order;
    // the issue in no release is the newest.
    let scrambled = [
        "1.0.0-alpha.1",
        "0.10.0",
        "1.0.0",
        "0.9",
        "1.0.0-beta",
        "0.10.1",
        "1.0.0-alpha",
        "0.10.0-rc.1",
    ];
    let issues: Vec<Issue> = scrambled
        .iter()
        .zip(1..)
        .map(|(version, number)| in_release(number, "qa", version))
        .chain([issue(99, "defined")])
        .collect();
    let all = RowFilter::default();
    let versions = |dir| -> Vec<Option<String>> {
        run(&issues, None, &all, sort(Column::Release, dir), 0)
            .rows
            .into_iter()
            .map(|r| r.release.map(|v| v.as_str().to_owned()))
            .collect()
    };
    let ascending: Vec<Option<String>> = order
        .iter()
        .map(|v| Some((*v).to_owned()))
        .chain([None])
        .collect();
    assert_eq!(versions(Direction::Asc), ascending);
    let descending: Vec<Option<String>> = order
        .iter()
        .rev()
        .map(|v| Some((*v).to_owned()))
        .chain([None])
        .collect();
    assert_eq!(versions(Direction::Desc), descending);
    // Pairs: leading zeros, a longer version, build metadata, case.
    let cmp = |a: &str, b: &str| version_order(&v(a), &v(b));
    assert_eq!(cmp("0.7.0", "0.10.0"), Ordering::Less);
    assert_eq!(cmp("1.0", "1.0.1"), Ordering::Less);
    assert_eq!(cmp("1.02.0", "1.2.0"), Ordering::Equal);
    assert_eq!(cmp("1.0.0+build.5", "1.0.0"), Ordering::Equal);
    assert_eq!(cmp("1.0.0-RC.1", "1.0.0-rc.1"), Ordering::Equal);
    assert_eq!(cmp("1.0.0-rc.2", "1.0.0-rc.10"), Ordering::Less);
    assert_eq!(cmp("2.0.0", "10.0.0"), Ordering::Less);
}

/* REQ-043: A-1 D-A3: pages of 100 with the total; a page past the last
gives the last page. */
#[test]
fn pages_of_a_hundred() {
    let issues: Vec<Issue> = (1..=250).map(|n| issue(n, "defined")).collect();
    let all = RowFilter::default();
    let first = run(&issues, None, &all, None, 0);
    assert_eq!((first.rows.len(), first.total, first.pages), (100, 250, 3));
    let last = run(&issues, None, &all, None, 2);
    // Newest first: the last page holds the oldest fifty.
    assert_eq!(
        (last.rows.len(), last.rows[0].number, last.page),
        (50, 50, 2)
    );
    assert_eq!(run(&issues, None, &all, None, 9).page, 2);
    let empty = run(&[], None, &all, None, 3);
    assert_eq!((empty.total, empty.page, empty.pages), (0, 0, 1));
}

/* REQ-060: the public sort contract exposes only current assigned, never legacy slots. */
#[test]
fn legacy_assignment_sort_columns_are_rejected() {
    assert_eq!(
        serde_json::from_str::<Column>("\"assigned\"").unwrap(),
        Column::Assigned
    );
    for legacy in ["owner", "reviewer", "qa_owner"] {
        assert!(
            serde_json::from_value::<Column>(serde_json::json!(legacy)).is_err(),
            "{legacy}"
        );
    }
}
