use super::*;

fn claim(pane: PaneId, agent: &str, cwd: &str, started_ms: u64) -> Claimant {
    Claimant { pane, agent: agent.into(), cwd: cwd.into(), started_ms }
}

fn conv(id: &str, created_ms: u64, cwd: Option<&str>) -> Conversation {
    Conversation { id: id.into(), created_ms, cwd: cwd.map(Into::into) }
}

#[test]
fn a_conversation_claimed_by_two_panes_goes_to_neither() {
    let found = BTreeMap::from([("agy".to_string(), vec![conv("conv-aaaa", 100, None), conv("conv-bbbb", 300, None)])]);
    let one = [claim(1, "agy", "/a", 200)];
    assert_eq!(assign(&one, &found, &BTreeSet::new()), vec![(1, "conv-bbbb".to_string())]);
    let two = [claim(1, "agy", "/a", 50), claim(2, "agy", "/b", 200)];
    assert!(assign(&two, &found, &BTreeSet::new()).is_empty());
    // Already held by another pane, or nothing newer than the agent: unknown.
    assert!(assign(&one, &found, &BTreeSet::from(["conv-bbbb".to_string()])).is_empty());
    assert!(assign(&[claim(1, "agy", "/a", 400)], &found, &BTreeSet::new()).is_empty());
}

#[test]
fn directories_separate_cursor_claims() {
    let found = BTreeMap::from([("cursor-agent".to_string(), vec![conv("conv-aaaa", 100, Some("/a")), conv("conv-bbbb", 90, Some("/b"))])]);
    let two = [claim(1, "cursor-agent", "/a", 10), claim(2, "cursor-agent", "/b", 10)];
    assert_eq!(assign(&two, &found, &BTreeSet::new()), vec![(1, "conv-aaaa".to_string()), (2, "conv-bbbb".to_string())]);
}

#[test]
fn stores_under_a_temp_home_are_read() {
    let home = tempfile::tempdir().unwrap();
    let agy = home.path().join(".gemini/antigravity-cli/conversations");
    std::fs::create_dir_all(&agy).unwrap();
    std::fs::write(agy.join("11111111-agy.db"), b"x").unwrap();
    std::fs::write(agy.join("11111111-agy.db-wal"), b"x").unwrap();
    std::fs::write(agy.join("bad id;.db"), b"x").unwrap();
    let chat = home.path().join(".cursor/chats/hash/22222222-cur");
    std::fs::create_dir_all(&chat).unwrap();
    std::fs::write(chat.join("meta.json"), r#"{"cwd":"/w","createdAtMs":5000000000000,"hasConversation":true}"#).unwrap();
    let got = scrape(home.path(), &[claim(1, "agy", "/w", 0), claim(2, "cursor-agent", "/w", 0)], &BTreeSet::new());
    let mut want = vec![(2, "22222222-cur".to_string())];
    // Creation times are not recorded by every filesystem; agy then stays unknown.
    if created_ms(&agy.join("11111111-agy.db")).is_some() {
        want.push((1, "11111111-agy".to_string()));
    }
    let mut got = got;
    got.sort();
    want.sort();
    assert_eq!(got, want);
}
