//========================================
//
// Copyright (c) 2026 PEZY Computing, K.K.
//
//========================================

//! What a response collects beat by beat, as pzvip_corebus's
//! `pzvip_corebus_payload_storage`.

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};

use crate::PzCoreBusResponseType;
use crate::config::PzCoreBusConfig;
use crate::item::{PzCoreBusItemHandle, end_unfinished};
use crate::signals::ResponseBeat;

/// An item waiting for its response, and the beats it has had.
struct Payload {
    item: PzCoreBusItemHandle,
    beats: Vec<ResponseBeat>,
}

impl Payload {
    /// Puts the beats into the item: the response's type (the first
    /// beat's), the error bits, the data of a response with data, and the
    /// information with its width in use.
    fn pack(self, config: &PzCoreBusConfig) -> PzCoreBusItemHandle {
        {
            let mut item = self.item.borrow_mut();
            item.response_type = self
                .beats
                .first()
                .map_or(PzCoreBusResponseType::Response, |b| b.response_type);
            item.error = self.beats.iter().map(|b| b.error).collect();
            item.response_data = if item.response_type == PzCoreBusResponseType::ResponseWithData {
                self.beats.iter().map(|b| b.data).collect()
            } else {
                Vec::new()
            };
            item.response_info = if config.params.response_info_width > 0 {
                self.beats.iter().map(|b| b.info).collect()
            } else {
                Vec::new()
            };
        }
        self.item
    }
}

/// The items waiting for their responses, by ID, in order: a response's
/// beats go to the oldest item of their ID.
#[derive(Default)]
pub(crate) struct ResponseStore {
    by_id: RefCell<HashMap<u32, VecDeque<Payload>>>,
}

impl ResponseStore {
    pub fn push(&self, item: PzCoreBusItemHandle) {
        let id = item.borrow().id;
        self.by_id
            .borrow_mut()
            .entry(id)
            .or_default()
            .push_back(Payload {
                item,
                beats: Vec::new(),
            });
    }

    /// The oldest item waiting with `id`, past those whose responses a
    /// slave dropped, which it takes out.
    pub fn front(&self, id: u32) -> Option<PzCoreBusItemHandle> {
        let mut by_id = self.by_id.borrow_mut();
        Self::live(&mut by_id, id).map(|p| p.item.clone())
    }

    /// The beats the oldest item with `id` has had.
    pub fn beats(&self, id: u32) -> usize {
        let mut by_id = self.by_id.borrow_mut();
        Self::live(&mut by_id, id).map_or(0, |p| p.beats.len())
    }

    /// Stores a beat to the oldest item with its ID; at the response's last
    /// beat, takes the item out, its beats packed.
    pub fn store(
        &self,
        beat: ResponseBeat,
        config: &PzCoreBusConfig,
    ) -> Option<PzCoreBusItemHandle> {
        let mut by_id = self.by_id.borrow_mut();
        Self::live(&mut by_id, beat.id)?.beats.push(beat);
        if beat.ends_response() {
            let queue = by_id.get_mut(&beat.id)?;
            queue.pop_front().map(|p| p.pack(config))
        } else {
            None
        }
    }

    /// The oldest item of `id` waiting for its response: those before it
    /// whose responses were dropped are taken out, and ended.
    fn live(by_id: &mut HashMap<u32, VecDeque<Payload>>, id: u32) -> Option<&mut Payload> {
        let queue = by_id.get_mut(&id)?;
        while queue.front().is_some_and(|p| p.item.borrow().drop_response) {
            let payload = queue.pop_front().expect("checked above");
            end_unfinished(&payload.item);
        }
        queue.front_mut()
    }

    /// Empties the store at a reset, ending the items left.
    pub fn clear(&self) {
        for (_, queue) in self.by_id.borrow_mut().drain() {
            for payload in queue {
                end_unfinished(&payload.item);
            }
        }
    }
}
