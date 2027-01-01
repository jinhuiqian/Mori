use super::*;
fn utf16(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

#[test]
fn mixed_extensions_and_multilingual_terms() {
    let labels = [
        "🪴 周报 alpha.PDF",
        "周报 beta.docx",
        "alpha 临时.jpg",
        "alpha 🪴 周报.txt",
    ]
    .map(utf16);
    let rows: Vec<_> = labels
        .iter()
        .map(|label| File { label, bytes: 32 })
        .collect();
    assert_eq!(
        visible(&rows, &utf16("周报 🪴 alpha"), 3, 3),
        Some(vec![0, 3])
    );
    assert_eq!(visible(&rows, &[], 3, 1), Some(vec![3, 1, 0]));
    assert_eq!(classify(&utf16("jpg"), true), Kind::Image);
    assert_eq!(classify(&utf16("jpg"), false), Kind::Other);
    assert_eq!(classify(&utf16("a.JPG.tmp"), false), Kind::Other);
}
#[test]
fn inbox_equal_keys_are_contiguous_and_pages_do_not_overlap() {
    let mut keys = [4, 7, 4, 1, 0, 7];
    let input = keys;
    inbox_order(&mut keys, false);
    let mut seen = [false; 6];
    let mut last = None;
    for item in keys {
        let index = (if item < 0 { !item } else { item }) as usize;
        assert!(!seen[index]);
        seen[index] = true;
        assert_eq!(item < 0, last == Some(input[index]));
        assert!(last.is_none_or(|v| v >= input[index]));
        last = Some(input[index]);
    }
    assert_eq!(page_size(201, 0), Some(100));
    assert_eq!(page_size(201, 200), Some(1));
    assert_eq!(page_size(201, usize::MAX), Some(0));
    assert_eq!(page_size(50001, 0), None);
}

#[test]
fn retryability_and_active_transfer_are_independent() {
    let mut words = vec![0; COUNTERS];
    words.extend([7 | 256, 5, 8, 1, 3, 2, 4, 2, 7, 6, 0]);
    assert_eq!(queue(&mut words), Some(9));
    assert_eq!(&words[..COUNTERS], &[1, 1, 2, 1, 2, 1, 2, 1, 1, 5, 0]);
    assert_eq!(
        &words[COUNTERS..COUNTERS + 9],
        &[0, 2, 3, 4, 5, 7, 8, 9, 10]
    );
}
