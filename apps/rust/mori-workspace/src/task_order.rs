//! Return a permutation of parent items. Hidden items keep their original
//! slots. Child checklists are rendered with their parent, never ranked.
pub fn moved(
    count: usize,
    from: usize,
    to: usize,
    visible: impl Fn(usize) -> bool,
) -> Option<Vec<usize>> {
    if !(2..=1000).contains(&count) || from == to {
        return None;
    }
    let slots = (0..count).filter(|&i| visible(i)).collect::<Vec<_>>();
    if from >= slots.len() || to >= slots.len() {
        return None;
    }
    let mut order = (0..count).collect::<Vec<_>>();
    let lo = from.min(to);
    let hi = from.max(to);
    for at in lo..=hi {
        let index = if at == to {
            from
        } else if from < to {
            at + 1
        } else {
            at - 1
        };
        order[slots[at]] = slots[index];
    }
    Some(order)
}
