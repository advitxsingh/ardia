use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::coordinator::AppCoordinator;
use crate::system_state::{SystemState, WatchGuard, WatchHub, current_for_hub};

impl AppCoordinator {
    pub(super) fn follow_system(
        &self,
        hub: &'static WatchHub,
        wake: Arc<super::LifecycleWake>,
    ) -> WatchGuard {
        let (me, forced) = (self.weak(), self.config.force_low_power);
        let first_power_due = AtomicBool::new(true);
        let watch = hub.watch(Arc::new(move || {
            wake.notify();
            let system = current_for_hub(Some(hub), forced);
            if !system.power_unread
                && first_power_due.swap(false, Ordering::AcqRel)
                && let Some(coordinator) = me.upgrade()
            {
                coordinator.post(move |coordinator| coordinator.take_over_first_power(system));
            }
        }));
        let system = current_for_hub(Some(hub), forced);
        self.bridge.lock().lifecycle.system = Some(system);
        watch
    }

    fn take_over_first_power(&self, system: SystemState) {
        {
            let mut bridge = self.bridge.lock();
            let known = bridge.lifecycle.system.as_mut();
            let Some(known) = known.filter(|known| known.power_unread) else {
                return;
            };
            *known = known.with_power_of(system);
        }
        self.update_battery_saver(false, false);
    }

    pub(super) fn system_now(&self) -> Option<SystemState> {
        let (hub, seen) = {
            let bridge = self.bridge.lock();
            let book = &bridge.lifecycle;
            (book.watch.system.as_ref().map(WatchGuard::hub), book.system)
        };
        hub.map(|hub| current_for_hub(Some(hub), self.config.force_low_power))
            .or(seen)
    }
}
