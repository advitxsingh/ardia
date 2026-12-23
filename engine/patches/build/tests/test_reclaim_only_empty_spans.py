from pathlib import Path
import unittest

REPO = Path(__file__).resolve().parents[4]
PATCH = REPO / 'engine/patches/chromium-reclaim-only-empty-spans.patch'
POLICY = REPO / 'engine/chromium/src/chrome/browser/ardia/ac_reclaim_policy.cc'
MAC_START = REPO / 'engine/ardiacore/src/ardia/core/ac_main_delegate.cc'
LINUX_START = REPO / 'engine/ardiacore-linux/src/ardia/linux/ac_linux_host.cc'
INSTALL = 'ardia::InstallReclaimPolicy();'


class ReclaimOnlyEmptySpans(unittest.TestCase):
    def test_the_flags_are_dropped_before_anything_uses_them(self):
        patch = PATCH.read_text()
        reclaim = patch[patch.index(' void MemoryReclaimer::Reclaim(int flags) {'):]
        self.assertLess(reclaim.index('+    flags &= PurgeFlags::kDecommitEmptySlotSpans;'),
                        reclaim.index('   internal::ScopedGuard lock('))
        self.assertIn('+  std::atomic<bool> only_empty_slot_spans_{false};', patch)

    def test_it_is_off_unless_the_switch_is_given(self):
        policy = POLICY.read_text()
        self.assertIn('BASE_FEATURE(kArdiaReclaimOnlyEmptySlotSpans,\n             base::FEATURE_DISABLED_BY_DEFAULT);', policy)
        install = policy[policy.index('void InstallReclaimPolicy() {'):]
        self.assertLess(install.index('if (!base::FeatureList::IsEnabled(kArdiaReclaimOnlyEmptySlotSpans)) {\n    return;'),
                        install.index('ReclaimOnlyEmptySlotSpans(true);'))

    def test_both_hosts_install_it_once_before_the_app_starts(self):
        mac, linux = MAC_START.read_text(), LINUX_START.read_text()
        self.assertEqual((mac.count(INSTALL), linux.count(INSTALL)), (1, 1))
        self.assertGreater(mac.index(INSTALL), mac.index('void PreBrowserStart() override {'))
        self.assertLess(mac.index(INSTALL), mac.index('void PostBrowserStart() override {'))
        self.assertLess(linux.index(INSTALL), linux.index('if (ardiacore::StartLinuxAppHost()) return;'))


if __name__ == '__main__':
    unittest.main()
