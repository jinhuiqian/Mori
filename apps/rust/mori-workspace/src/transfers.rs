//! Numeric projection for the island. A row index is valid only for this
//! snapshot. No file, device or batch identifier crosses the ABI.
const FIELDS: usize = 6;
const OUTPUT: usize = 10;
const PREPARING: i64 = 0;
const QUEUED: i64 = 1;
const TRANSFERRING: i64 = 2;
const AWAITING: i64 = 3;
const SAVED: i64 = 4;
const STOPPED: std::ops::RangeInclusive<i64> = 5..=8;

// Incoming rows follow the outgoing rows in the same block.
const RECEIVING: i64 = 9;
const RECEIVED: i64 = 10;
const INACTIVE: i64 = 11;

#[derive(Default, Clone)]
struct Batch {
    count: i64,
    saved: i64,
    stopped: i64,
    total: i64,
    done: i64,
    queued: Option<usize>,
}
impl Batch {
    fn add(&mut self, i: usize, row: &[i64]) {
        let size = row[2].clamp(1, 1 << 30);
        self.count += 1;
        self.total += size;
        match row[0] {
            SAVED => {
                self.saved += 1;
                self.done += size;
            }
            AWAITING => self.done += size,
            TRANSFERRING => {
                self.done += if row[3] > 0 {
                    row[3].min(size)
                } else {
                    row[1].clamp(0, 100) * size / 100
                }
            }
            QUEUED if self.queued.is_none() => self.queued = Some(i),
            status if STOPPED.contains(&status) => self.stopped += 1,
            _ => {}
        }
    }
    fn percent(&self) -> i64 {
        100 * self.done / self.total
    }
}

#[derive(PartialEq, Eq, Clone, Copy)]
#[repr(i64)]
enum Phase {
    Sending = 1,
    Confirm,
    Preparing,
    Queued,
    Sent,
    Receiving,
    Saving,
    Received,
}
type Signal = [i64; 5];
fn signal(row: usize, phase: Phase, percent: i64, batch: Option<&Batch>) -> Signal {
    let (index, count) = batch.map_or((0, 0), |b| {
        ((b.saved + b.stopped + 1).clamp(1, b.count), b.count)
    });
    [
        row as i64,
        phase as i64,
        percent.clamp(0, 100),
        index,
        count,
    ]
}

/// The first ten words are reserved for the live signal and the receipt.
/// Each input has state, percent, total, done, batch slot and change kind.
/// Change kinds are 0 (unchanged or first snapshot), 1 (added) and 2 (changed).
pub fn project(data: &mut [i64]) -> Option<usize> {
    let (out, rows) = data.split_at_mut_checked(OUTPUT)?;
    if rows.len() % FIELDS != 0 || rows.len() / FIELDS > 50_000 {
        return None;
    }
    let count = rows.len() / FIELDS;
    let mut groups = Vec::new();
    for (i, row) in rows.chunks_exact(FIELDS).enumerate() {
        if !(0..=INACTIVE).contains(&row[0]) || !(0..=2).contains(&row[5]) {
            return None;
        }
        let group = usize::try_from(row[4]).ok()?;
        if group != 0 {
            if group > count || row[0] >= RECEIVING {
                return None;
            }
            if groups.len() < group {
                groups.resize(group, Batch::default())
            }
            groups[group - 1].add(i, row);
        }
    }
    let (mut sending, mut receiving, mut waiting, mut receipt) = (None, None, None::<Signal>, None);
    for (i, row) in rows.chunks_exact(FIELDS).enumerate() {
        let batch = (row[4] as usize)
            .checked_sub(1)
            .and_then(|j| groups.get(j))
            .filter(|b| b.count > 1);
        let progress = batch.map_or(row[1], Batch::percent);
        match row[0] {
            TRANSFERRING if sending.is_none() => {
                sending = Some(signal(i, Phase::Sending, progress.min(99), batch))
            }
            AWAITING if !waiting.is_some_and(|w| w[1] == Phase::Confirm as i64) => {
                waiting = Some(signal(
                    i,
                    Phase::Confirm,
                    batch.map_or(100, Batch::percent),
                    batch,
                ))
            }
            PREPARING if waiting.is_none() => {
                waiting = Some(signal(i, Phase::Preparing, progress, batch))
            }
            QUEUED if row[5] != 0 && receipt.is_none() => {
                receipt = Some(signal(
                    i,
                    Phase::Queued,
                    batch.map_or(0, Batch::percent),
                    batch,
                ))
            }
            SAVED if row[5] == 2 => {
                if let Some(b) = batch.filter(|b| b.count != b.saved) {
                    if let Some(next) = b.queued {
                        receipt
                            .get_or_insert_with(|| signal(next, Phase::Queued, b.percent(), batch));
                    }
                } else {
                    receipt = Some(signal(i, Phase::Sent, 100, None));
                }
            }
            RECEIVING if receiving.is_none() => {
                let phase = if progress >= 100 {
                    Phase::Saving
                } else {
                    Phase::Receiving
                };
                receiving = Some(signal(i, phase, progress, None));
            }
            RECEIVED if row[5] == 2 && receipt.is_none() => {
                receipt = Some(signal(i, Phase::Received, 100, None))
            }
            _ => {}
        }
    }
    out[..5].copy_from_slice(&sending.or(receiving).or(waiting).unwrap_or([0; 5]));
    out[5..].copy_from_slice(&receipt.unwrap_or([0; 5]));
    Some(OUTPUT)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn run(rows: &[[i64; 6]]) -> Vec<i64> {
        let mut block = vec![0; OUTPUT];
        block.extend(rows.iter().flatten().copied());
        let result = project(&mut block).unwrap();
        block.truncate(result);
        block
    }
    #[test]
    fn changes_are_grouped_by_the_original_selection() {
        let mut rows = [[SAVED, 100, 80, 0, 1, 2], [QUEUED, 0, 20, 0, 1, 0]];
        assert_eq!(&run(&rows)[5..], &[1, Phase::Queued as i64, 80, 2, 2]);
        rows[0][5] = 0;
        rows[1] = [TRANSFERRING, 90, 20, 5, 1, 2];
        assert_eq!(&run(&rows)[..5], &[1, Phase::Sending as i64, 85, 2, 2]);
        rows[1] = [SAVED, 100, 20, 0, 1, 2];
        assert_eq!(&run(&rows)[5..], &[1, Phase::Sent as i64, 100, 0, 0]);
        rows[1][5] = 0;
        assert_eq!(run(&rows), [0; 10]);
    }
    #[test]
    fn active_work_wins_and_save_waits_for_confirmation() {
        let mut rows = [
            [PREPARING, 0, 1, 0, 0, 0],
            [AWAITING, 99, 1, 0, 0, 0],
            [RECEIVING, 100, 1, 0, 0, 0],
        ];
        assert_eq!(&run(&rows)[..3], &[2, Phase::Saving as i64, 100]);
        rows[2][0] = RECEIVED;
        assert_eq!(&run(&rows)[..3], &[1, Phase::Confirm as i64, 100]);
    }
}
