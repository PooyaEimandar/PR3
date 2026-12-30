use ignore::Rules;

#[test]
fn names_and_stars() {
    let rules = Rules::parse("*.log\ntarget/\n");
    assert!(rules.ignores("a.log", false));
    assert!(rules.ignores("deep/down/a.log", false));
    assert!(rules.ignores("target", true));
    assert!(!rules.ignores("target", false));
    assert!(!rules.ignores("a.logs", false));
}

#[test]
fn the_last_rule_decides() {
    let rules = Rules::parse("*.log\n!keep.log\n");
    assert!(!rules.ignores("keep.log", false));
    assert!(rules.ignores("other.log", false));
}

#[test]
fn inside_an_ignored_folder() {
    let rules = Rules::parse("build/\n!build/keep.txt\n");
    assert!(rules.ignores("build/keep.txt", false));
}

#[test]
fn folders_in_the_middle() {
    let rules = Rules::parse("a/**/b\n");
    assert!(rules.ignores("a/b", false));
    assert!(rules.ignores("a/x/y/b", false));
    assert!(!rules.ignores("a/xb", false));
}
