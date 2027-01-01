//! Successful results only. Lives in the disposable translation process,
//! never in the UI or on disk. Do not retain a second copy of the source.
use ring::digest::{digest, SHA256};
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};
type Stops = Vec<(usize, usize)>;
#[derive(PartialEq, Eq)]
pub(super) struct Key(u8, i32, [u8; 32]);
impl Key {
    pub fn new(provider: u8, lang: i32, source: &str) -> Self {
        let mut sha = [0; 32];
        sha.copy_from_slice(digest(&SHA256, source.as_bytes()).as_ref());
        Self(provider, lang, sha)
    }
}
#[derive(Default)]
pub(super) struct Memo(VecDeque<(Instant, Key, String, Stops)>);
impl Memo {
    pub fn get(&mut self, key: &Key) -> Option<(String, Stops)> {
        while self
            .0
            .front()
            .is_some_and(|item| item.0.elapsed() >= Duration::from_secs(20))
        {
            self.0.pop_front();
        }
        self.0
            .iter()
            .rev()
            .find(|(_, k, _, _)| k == key)
            .map(|(_, _, s, stops)| (s.clone(), stops.clone()))
    }
    pub fn put(&mut self, key: Key, answer: &str, stops: &[(usize, usize)]) {
        if answer.is_empty() || answer.len() > 4096 || stops.len() > 32 {
            return;
        }
        if self.0.len() >= 16 {
            self.0.pop_front();
        }
        self.0
            .push_back((Instant::now(), key, answer.to_owned(), stops.to_vec()));
    }
}

#[test]
fn scoped_by_source_target_and_provider_and_bounded() {
    let mut memo = Memo::default();
    let key = || Key::new(0, 0, "A");
    memo.put(key(), "第一个", &[(1, 9)]);
    assert_eq!(memo.get(&key()), Some(("第一个".into(), vec![(1, 9)])));
    for other in [
        Key::new(0, 0, "a"),
        Key::new(1, 0, "A"),
        Key::new(0, 1, "A"),
    ] {
        assert!(memo.get(&other).is_none());
    }
    memo.0[0].0 -= Duration::from_secs(21);
    assert!(memo.get(&key()).is_none());
    for i in 0..20 {
        memo.put(Key::new(0, 0, &i.to_string()), "x", &[]);
    }
    assert_eq!(memo.0.len(), 16);
}
