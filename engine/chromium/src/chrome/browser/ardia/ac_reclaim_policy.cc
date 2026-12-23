// Copyright 2026 Ardia. Apache-2.0.

#include "chrome/browser/ardia/ac_reclaim_policy.h"

#include "base/feature_list.h"
#include "base/memory/memory_pressure_level.h"
#include "base/memory/memory_pressure_listener.h"
#include "base/metrics/field_trial_params.h"
#include "base/no_destructor.h"
#include "partition_alloc/buildflags.h"

#if PA_BUILDFLAG(USE_PARTITION_ALLOC)
#include "partition_alloc/memory_reclaimer.h"
#endif

namespace ardia {
namespace {

BASE_FEATURE(kArdiaReclaimOnlyEmptySlotSpans,
             base::FEATURE_DISABLED_BY_DEFAULT);
BASE_FEATURE_PARAM(bool,
                   kArdiaReclaimOnlyEmptySlotSpansUnderPressure,
                   &kArdiaReclaimOnlyEmptySlotSpans,
                   "under-pressure",
                   false);

void ReclaimOnlyEmptySlotSpans(bool only) {
#if PA_BUILDFLAG(USE_PARTITION_ALLOC)
  ::partition_alloc::MemoryReclaimer::Instance()->SetOnlyEmptySlotSpans(only);
#endif
}

class PressureReclaimPolicy : public base::MemoryPressureListener {
 public:
  PressureReclaimPolicy()
      : registration_(
            base::MemoryPressureListenerTag::kMemoryReclaimerPressureListener,
            this) {
    OnMemoryPressure(memory_pressure_level());
  }

  void OnMemoryPressure(base::MemoryPressureLevel level) override {
    ReclaimOnlyEmptySlotSpans(level != base::MEMORY_PRESSURE_LEVEL_NONE);
  }

 private:
  base::MemoryPressureListenerRegistration registration_;
};

}

void InstallReclaimPolicy() {
  if (!base::FeatureList::IsEnabled(kArdiaReclaimOnlyEmptySlotSpans)) {
    return;
  }
  if (kArdiaReclaimOnlyEmptySlotSpansUnderPressure.Get()) {
    static base::NoDestructor<PressureReclaimPolicy> policy;
    return;
  }
  ReclaimOnlyEmptySlotSpans(true);
}

}
