use super::*;
use std::collections::BTreeMap;
#[cfg(test)]
mod desktop_tests;
impl History {
    // Android speaks the original two-actor protocol. The desktop is the hub:
    // acknowledge a phone's dots only to that pairing, and give each accepted
    // edit a desktop dot before exposing it to any other phone.
    fn rebase(&mut self) -> Result<()> {
        let mut next = self.clock()?;
        for row in &mut self.rows {
            if row.dots[0] != 0 {
                if next >= i64::MAX - 100_000 {
                    return Err(INVALID);
                }
                row.dots = [0, next];
                self.vector[1] = next;
                next += 1;
            }
        }
        self.vector[0] = 0;
        Ok(())
    }

    fn projected(row: &Record, peer: &str, seen: i64) -> [i64; 2] {
        if let Some((owner, stamp)) = &row.origin {
            if owner.as_ref() == peer && *stamp <= seen {
                return [*stamp, 0];
            }
        }
        row.dots
    }

    fn outbound(&self, peer: &str) -> Value {
        let seen = self.phone_clocks.get(peer).copied().unwrap_or(0);
        // Build the wire rows explicitly, before serialization. Do not clone
        // or serialize hidden text, origin mappings, pins or local settings.
        let rows: Vec<_> = self
            .rows
            .iter()
            .filter(|r| !r.secret)
            .map(|r| {
                json!({
                    "id": r.id,
                    "text": r.text,
                    "dots": Self::projected(r, peer, seen),
                    "at": r.at,
                    "source": r.source,
                    "secret": false,
                })
            })
            .collect();
        json!({"vector":[seen,self.vector[1]], "epoch":self.epoch,
               "policy":[0,0], "sensitivePolicy":[0,0], "recording":true, "sensitive":false,
               "rows":rows})
    }

    fn merge_phone(&self, peer: &str, other: &History) -> Result<Self> {
        let mut local = self.clone();
        if local.vector[0] > 0 {
            local.rebase()?;
        }
        let seen = local.phone_clocks.get(peer).copied();
        local.vector[0] = seen.unwrap_or(0);
        // A first snapshot, or one from a different desktop timeline,
        // must not delete Windows records by omission.
        if other.vector[1] > local.vector[1] || (seen.is_none() && other.vector[1] != 0) {
            local.vector[1] = local.vector[1].max(other.vector[1]);
            let ids: std::collections::HashSet<_> =
                other.rows.iter().map(|r| r.id.as_ref()).collect();
            let mut next = local.clock()?;
            for row in &mut local.rows {
                if row.dots[1] <= other.vector[1] && !ids.contains(row.id.as_ref()) {
                    if next >= i64::MAX - 100_000 {
                        return Err(INVALID);
                    }
                    row.dots[1] = next;
                    row.origin = None;
                    local.vector[1] = next;
                    next += 1;
                }
            }
        }

        // Compare on the phone's timeline. Otherwise an item deleted on
        // its source between upload and acknowledgement reappears as a
        // brand new desktop copy. The map never leaves this merge.
        let mut original = std::collections::HashMap::new();
        for row in &mut local.rows {
            if let Some(origin) = &row.origin {
                original.insert(row.id.clone(), (row.dots[1], origin.clone()));
                row.dots = Self::projected(row, peer, local.vector[0]);
            }
        }
        let mut merged = local.merge(other)?;
        if seen.is_none() {
            let slot = peer.split(':').next();
            merged
                .phone_clocks
                .retain(|id, _| id.split(':').next() != slot);
            if merged.phone_clocks.len() >= 64 {
                merged.phone_clocks.pop_first();
            }
        }
        merged.phone_clocks.insert(peer.into(), merged.vector[0]);
        let peer: Text = peer.into();
        for row in &mut merged.rows {
            let phone = row.dots[0];
            row.origin = None;
            if let Some((pc, old)) = original.get(&row.id) {
                if (old.0 == peer && old.1 == phone && row.dots[1] == 0)
                    || (phone == 0 && row.dots[1] == *pc)
                {
                    row.dots = [0, *pc];
                    row.origin = Some(old.clone());
                    continue;
                }
            }
            if phone != 0 && row.source == 0 && !row.secret {
                row.origin = Some((peer.clone(), phone));
            }
        }
        merged.rebase()?;
        Ok(merged)
    }

    fn header(&self) -> [i64; 10] {
        [
            self.vector[0],
            self.vector[1],
            self.epoch[0],
            self.epoch[1],
            self.policy[0],
            self.policy[1],
            self.sensitive_policy[0],
            self.sensitive_policy[1],
            self.recording.into(),
            self.sensitive.into(),
        ]
    }
    fn merge(&self, other: &History) -> Result<Self> {
        let mut keys = BTreeMap::<&str, [Option<&Record>; 2]>::new();
        for (side, h) in [self, other].iter().enumerate() {
            for r in &h.rows {
                keys.entry(&r.id).or_default()[side] = Some(r)
            }
        }
        let pairs: Vec<_> = keys.into_values().collect();
        let mut raw = Vec::with_capacity(20 + 12 * pairs.len());
        raw.extend(self.header());
        raw.extend(other.header());
        for pair in &pairs {
            for r in pair {
                raw.extend(r.map_or([0; 6], |r| {
                    [
                        r.dots[0],
                        r.dots[1],
                        r.at,
                        r.source as i64,
                        r.secret.into(),
                        r.cost,
                    ]
                }))
            }
        }
        let count = mori_sync::clipboard_merge(&mut raw, now());
        if count < 0 {
            return Err(INVALID);
        }
        let mut h = History {
            phone_clocks: self.phone_clocks.clone(),
            vector: [raw[0], raw[1]],
            epoch: [raw[2], raw[3]],
            policy: [raw[4], raw[5]],
            sensitive_policy: [raw[6], raw[7]],
            recording: raw[8] != 0,
            sensitive: raw[9] != 0,
            rows: Vec::with_capacity(count as usize),
        };
        for p in raw[10..].chunks_exact(5).take(count as usize) {
            let mut row = pairs[p[0] as usize][p[1] as usize].ok_or(INVALID)?.clone();
            row.dots = [p[2], p[3]];
            row.secret = p[4] != 0;
            if row.secret {
                row.kind = None
            }
            h.rows.push(row);
        }
        Ok(h)
    }
}
impl Library {
    pub(in super::super) fn snapshot(&mut self, root: &Path, peer: &str) -> Result<Value> {
        self.open(root)?;
        let history = self.history.as_mut().ok_or(INVALID)?;
        if history.vector[0] > 0 {
            let mut canonical = history.clone();
            canonical.rebase()?;
            write(root, HISTORY, &canonical)?;
            *history = canonical;
        }
        if history.prune(now())? {
            write(root, HISTORY, history)?
        }
        Ok(history.outbound(peer))
    }
    pub(in super::super) fn merge_history(
        &mut self,
        root: &Path,
        peer: &str,
        mut remote: Value,
        active: &dyn Fn() -> bool,
    ) -> Result<Option<View>> {
        remote.as_object_mut().ok_or(INVALID)?.remove("phoneClocks");
        let mut other = History::checked(serde_json::from_value(remote).map_err(|_| INVALID)?)?;
        for row in &mut other.rows {
            if row.secret {
                return Err(INVALID);
            }
            row.origin = None;
        }
        if other.rows.iter().map(|r| r.cost).sum::<i64>() > 20 << 20 {
            return Err(INVALID);
        }
        self.open(root)?;
        let h = self.history.as_ref().ok_or(INVALID)?;
        let next = h.merge_phone(peer, &other)?;
        let same_contents = next.header() == h.header()
            && next.rows.len() == h.rows.len()
            && next.rows.iter().zip(&h.rows).all(|(a, b)| {
                a.id == b.id
                    && a.dots == b.dots
                    && a.origin == b.origin
                    && a.at == b.at
                    && a.secret == b.secret
                    && a.source == b.source
            });
        if same_contents && next.phone_clocks == h.phone_clocks {
            return Ok(None);
        }
        if !active() {
            return Err(STALE);
        }
        self.remove_protected_pins(root, &next)?;
        if !active() {
            return Err(STALE);
        }
        write(root, HISTORY, &next)?;
        self.history = Some(next);
        // Persist first contact even for an empty phone, without an extra
        // UI refresh or a second history upload just for the cursor.
        Ok((!same_contents).then(|| self.history_view()))
    }
    pub(super) fn remove_protected_pins(&mut self, root: &Path, new: &History) -> Result<()> {
        let current = self.pins.as_ref().ok_or(INVALID)?;
        let mut pins = current.clone();
        pins.retain(|p| !new.rows.iter().any(|r| r.secret && r.id == p.id));
        if pins.len() != current.len() {
            write(root, PINS, &pins)?;
            self.pins = Some(pins)
        }
        Ok(())
    }
}
