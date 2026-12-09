//========================================
//
// Copyright (c) 2026 PEZY Computing, K.K.
//
//========================================

//! The item waiters, as pzvip_corebus's sequencers': children of the
//! sequencers, each taking the items of one of the monitor's ports, for
//! the sequences to wait for the next one, or the next one of an ID.

use std::pin::Pin;

use verald::prelude::*;

use crate::item::PzCoreBusItemHandle;
use crate::monitor::{PzCoreBusMonitor, PzCoreBusSide};

/// A monitor's port, where an item is published: at its command's end
/// (`Command`), its request's end (`Request`), its response's end
/// (`Response`), or its own end (`Item`, the agent's analysis port).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PzCoreBusMonitorPort {
    Command,
    Request,
    Response,
    Item,
}

/// An item a waiter waits for.
pub type PzCoreBusItemFuture = Pin<Box<dyn Future<Output = PzCoreBusItemHandle>>>;

/// The items of one of the monitor's ports, keyed by their IDs, as
/// pzvip_corebus's `pzvip_corebus_item_waiter`: a child of a sequencer,
/// which its agent subscribes to the port.
#[component(component)]
pub struct PzCoreBusItemWaiter {
    waiter: ItemWaiter<PzCoreBusItemHandle, u32>,
}

#[component(component, passive)]
impl Component for PzCoreBusItemWaiter {
    type Context = ();

    fn build(_scope: &Scope, (): ()) -> Result<Self, TestError> {
        Ok(PzCoreBusItemWaiter {
            waiter: ItemWaiter::new(|item: &PzCoreBusItemHandle| item.borrow().id),
        })
    }
}

impl PzCoreBusItemWaiter {
    /// Takes the items `port` publishes.
    pub fn subscribe_to(&self, port: &AnalysisPort<PzCoreBusItemHandle>) {
        self.waiter.subscribe_to(port);
    }

    /// The next item published after the call, of `id` if given: the
    /// future is registered at the call, so it may be made before the
    /// access is sent and awaited after.
    pub fn wait(&self, id: Option<u32>) -> PzCoreBusItemFuture {
        match id {
            Some(id) => Box::pin(self.waiter.by_key(id)),
            None => Box::pin(self.waiter.next()),
        }
    }
}

/// The waiters of a sequencer, one per monitor's port.
pub struct PzCoreBusItemWaiters {
    pub command: Instance<PzCoreBusItemWaiter>,
    pub request: Instance<PzCoreBusItemWaiter>,
    pub response: Instance<PzCoreBusItemWaiter>,
    pub item: Instance<PzCoreBusItemWaiter>,
}

impl PzCoreBusItemWaiters {
    /// Makes them as the sequencer's children.
    pub(crate) fn create(scope: &Scope) -> Result<Self, TestError> {
        Ok(PzCoreBusItemWaiters {
            command: scope.create_instance("command_item_waiter", ())?,
            request: scope.create_instance("request_item_waiter", ())?,
            response: scope.create_instance("response_item_waiter", ())?,
            item: scope.create_instance("item_waiter", ())?,
        })
    }

    /// The waiter of `port`.
    pub fn get(&self, port: PzCoreBusMonitorPort) -> &Instance<PzCoreBusItemWaiter> {
        match port {
            PzCoreBusMonitorPort::Command => &self.command,
            PzCoreBusMonitorPort::Request => &self.request,
            PzCoreBusMonitorPort::Response => &self.response,
            PzCoreBusMonitorPort::Item => &self.item,
        }
    }

    /// The next item `port` publishes after the call, of `id` if given
    /// ([`PzCoreBusItemWaiter::wait`]).
    pub fn wait(&self, port: PzCoreBusMonitorPort, id: Option<u32>) -> PzCoreBusItemFuture {
        self.get(port).borrow().wait(id)
    }

    /// Subscribes them to `monitor`'s ports.
    pub(crate) fn subscribe<S: PzCoreBusSide>(&self, monitor: &PzCoreBusMonitor<S>) {
        self.command.subscribe_to(&monitor.command_item_port());
        self.request.subscribe_to(&monitor.request_item_port());
        self.response.subscribe_to(&monitor.response_item_port());
        self.item.subscribe_to(&monitor.analysis_port());
    }
}
