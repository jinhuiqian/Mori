//! Nearby devices exist only between an explicit Search and Stop. The
//! WinRT event closures retain weak references, never a panel or HWND.
use super::{profiles::upper, winrt::*, Device};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};
use windows::{
    core::Result,
    Devices::Enumeration::{
        DeviceInformation, DeviceInformationUpdate, DeviceWatcher, DeviceWatcherStatus,
    },
    Foundation::{EventRegistrationToken, TypedEventHandler},
};

#[derive(Clone)]
struct Candidate {
    id: Vec<u16>,
    name: Vec<u16>,
    container: Vec<u16>,
    classic: u64,
    le: u64,
    order: u64,
}
struct Entry {
    info: DeviceInformation,
    order: u64,
    candidate: Option<Candidate>,
}
impl Entry {
    fn refresh(&mut self, le: bool) -> Result<()> {
        self.candidate = None;
        let pairing = self.info.Pairing()?;
        if pairing.IsPaired()? || !pairing.CanPair()? {
            return Ok(());
        }
        if !property(&self.info, "System.Devices.Aep.IsPresent")
            .and_then(|v| v.GetBoolean())
            .unwrap_or(true)
        {
            return Ok(());
        }
        let name = safe_label(self.info.Name()?.as_wide());
        let id = self.info.Id()?.as_wide().to_vec();
        if name.is_empty() || id.is_empty() {
            return Ok(());
        }
        let address = address(&self.info);
        self.candidate = Some(Candidate {
            id,
            name,
            container: container(&self.info),
            order: self.order,
            classic: if le { 0 } else { address },
            le: if le { address } else { 0 },
        });
        Ok(())
    }
}
#[derive(Default)]
struct Store {
    devices: BTreeMap<Vec<u16>, Entry>,
    order: u64,
}
// A click leases the live discovery result only until the job can take its
// own reference. The UI never waits on a DeviceWatcher callback or WinRT.
#[derive(Clone)]
#[cfg_attr(test, derive(Default))]
pub(super) struct PairSource(Arc<Mutex<Store>>);
impl PairSource {
    pub(super) fn resolve(self, wanted: &Device) -> Option<DeviceInformation> {
        let store = self.0.lock().ok()?;
        let row = store.devices.get(&wanted.id)?;
        let current = row.candidate.as_ref()?;
        (current.name == wanted.name
            && current.classic == wanted.classic
            && current.le == wanted.le)
            .then(|| row.info.clone())
    }
}
struct Watch {
    source: DeviceWatcher,
    added: EventRegistrationToken,
    updated: EventRegistrationToken,
    removed: EventRegistrationToken,
}
impl Watch {
    fn start(state: &Arc<Mutex<Store>>, le: bool) -> Result<Self> {
        let source = DeviceInformation::CreateWatcherWithKindAqsFilterAndAdditionalProperties(
            &selector(le, false)?,
            &fields()?,
            KIND,
        )?;
        let weak = Arc::downgrade(state);
        let added = source.Added(&TypedEventHandler::<DeviceWatcher, DeviceInformation>::new(
            move |_, item| {
                let (Some(state), Some(item)) = (weak.upgrade(), item.as_ref()) else {
                    return Ok(());
                };
                let Ok(id) = item.Id() else { return Ok(()) };
                if id.is_empty() {
                    return Ok(());
                }
                let Ok(mut store) = state.lock() else {
                    return Ok(());
                };
                if store.devices.len() >= 256 {
                    return Ok(());
                }
                store.order = store.order.wrapping_add(1);
                let mut row = Entry {
                    info: item.clone(),
                    order: store.order,
                    candidate: None,
                };
                let _ = row.refresh(le);
                store.devices.insert(id.as_wide().to_vec(), row);
                Ok(())
            },
        ))?;
        let weak = Arc::downgrade(state);
        let updated = source.Updated(
            &TypedEventHandler::<DeviceWatcher, DeviceInformationUpdate>::new(move |_, event| {
                let (Some(state), Some(event)) = (weak.upgrade(), event.as_ref()) else {
                    return Ok(());
                };
                let Ok(id) = event.Id() else { return Ok(()) };
                let Ok(mut store) = state.lock() else {
                    return Ok(());
                };
                if let Some(row) = store.devices.get_mut(id.as_wide()) {
                    if row.info.Update(event).is_ok() {
                        let _ = row.refresh(le);
                    }
                }
                Ok(())
            }),
        )?;
        let weak = Arc::downgrade(state);
        let removed = source.Removed(
            &TypedEventHandler::<DeviceWatcher, DeviceInformationUpdate>::new(move |_, event| {
                let (Some(state), Some(event)) = (weak.upgrade(), event.as_ref()) else {
                    return Ok(());
                };
                let Ok(id) = event.Id() else { return Ok(()) };
                let Ok(mut store) = state.lock() else {
                    return Ok(());
                };
                store.devices.remove(id.as_wide());
                Ok(())
            }),
        )?;
        source.Start()?;
        Ok(Self {
            source,
            added,
            updated,
            removed,
        })
    }
    fn running(&self) -> bool {
        matches!(
            self.source.Status(),
            Ok(DeviceWatcherStatus::Started | DeviceWatcherStatus::EnumerationCompleted)
        )
    }
}
impl Drop for Watch {
    fn drop(&mut self) {
        let _ = self.source.RemoveAdded(self.added);
        let _ = self.source.RemoveUpdated(self.updated);
        let _ = self.source.RemoveRemoved(self.removed);
        if self.running() {
            let _ = self.source.Stop();
        }
    }
}
pub struct Scan {
    // End the callback lease before shutting down the watchers.
    state: Arc<Mutex<Store>>,
    watchers: [Option<Watch>; 2],
}

impl Scan {
    pub(super) fn source(&self) -> PairSource {
        PairSource(self.state.clone())
    }
    pub(super) fn start() -> Self {
        let state = Arc::new(Mutex::new(Store::default()));
        let watchers = [false, true].map(|le| Watch::start(&state, le).ok());
        Self { state, watchers }
    }
    pub(super) fn running(&self) -> bool {
        self.watchers.iter().flatten().any(Watch::running)
    }
    pub(super) fn merge(&self, devices: &mut Vec<Device>) {
        let candidates = {
            let Ok(state) = self.state.lock() else { return };
            state
                .devices
                .values()
                .filter_map(|v| v.candidate.clone())
                .collect()
        };
        append(devices, candidates);
    }
}

fn append(devices: &mut Vec<Device>, mut found: Vec<Candidate>) {
    found.sort_by_key(|c| c.order);
    // Headsets can advertise a companion LE endpoint before the actual
    // audio endpoint. Prefer classic only for a verified duplicate, keeping
    // first discovery order and distinct devices with the same name.
    let mut primary = Vec::<Candidate>::new();
    for row in found {
        let address = row.classic.max(row.le);
        if let Some(existing) = primary.iter_mut().find(|old| {
            (address != 0 && address == old.classic.max(old.le))
                || (!row.container.is_empty() && old.container == row.container)
        }) {
            if row.classic != 0 && existing.classic == 0 {
                *existing = row;
            }
        } else {
            primary.push(row);
        }
    }
    let mut containers = std::collections::BTreeSet::new();
    for row in primary {
        let address = if row.classic != 0 {
            row.classic
        } else {
            row.le
        };
        if row.id.is_empty() || row.name.is_empty() {
            continue;
        }
        if devices.iter().any(|known| {
            row.id == known.id
                || (address != 0 && (address == known.classic || address == known.le))
                || (!row.container.is_empty()
                    && row.container.iter().copied().map(upper).eq(known
                        .id
                        .iter()
                        .copied()
                        .map(upper)))
        }) {
            continue;
        }
        if !row.container.is_empty() && !containers.insert(row.container) {
            continue;
        }
        devices.push(Device {
            id: row.id,
            name: row.name,
            battery: -1,
            classic: row.classic,
            le: row.le,
            nearby: true,
            ..Device::default()
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn discovery_deduplicates_profiles_without_collapsing_shared_friendly_names() {
        let text = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
        let mut rows = vec![Device {
            id: text("paired"),
            name: text("Headphones"),
            classic: 1,
            battery: 88,
            connected: true,
            paired: true,
            ..Default::default()
        }];
        let candidate = |id: &str, classic, le, order| Candidate {
            id: text(id),
            name: text("Headphones"),
            container: Vec::new(),
            classic,
            le,
            order,
        };
        append(
            &mut rows,
            vec![
                candidate("le-alias", 0, 2, 2),
                candidate("already-paired", 1, 0, 0),
                candidate("local-new", 2, 0, 1),
                candidate("ble-first", 0, 3, 3),
                candidate("audio-later", 3, 0, 4),
                candidate("another", 0, 4, 5),
            ],
        );
        assert_eq!(rows.len(), 4);
        assert_eq!(rows[2].id, text("audio-later"));
        assert_eq!(rows[3].id, text("another"));
        assert!(rows[0].can_remove() && !rows[0].can_pair());
        assert!(rows[1].can_pair() && !rows[1].can_remove());
        assert_eq!(rows[1].id, text("local-new"));
    }
}
